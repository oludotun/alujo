//! One inventory for collection, current-state checks and journal backups.
//! Retained originals are content-addressed separately from decoded PCM.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Inventory {
    pub(super) wavs: Map<(u32, usize)>,
    pub(super) originals: BTreeSet<String>,
    states: BTreeSet<String>,
    prints: BTreeSet<String>,
    current_prints: Map<u64>,
}

fn digest(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

fn local(root: &Path, folder: &str, name: &str) -> Result<PathBuf> {
    let dir = root.join(folder);
    let path = dir.join(name);
    if dir.is_symlink() || path.is_symlink() {
        return Err(Error::new(
            "E_PERMISSION",
            folder,
            format!("Linked media {name}"),
        ));
    }
    if !path.is_file() {
        return Err(Error::new("E_ASSET_MISSING", folder, name));
    }
    Ok(path)
}

fn check_bytes(
    path: &Path,
    key: &str,
    kind: &str,
    limit: u64,
    expected: Option<u64>,
) -> Result<()> {
    let mut file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let bad = || Error::new("E_VERIFY", kind, format!("Damaged {kind} file {key}"));
    if size > limit
        || expected.is_some_and(|n| size != n)
        || (kind == "freeze" && (size == 0 || size % 8 != 0))
    {
        return Err(bad());
    }
    let mut hash = blake3::Hasher::new();
    let mut buf = vec![0; 65536];
    let mut left = size;
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n])?;
        if kind == "freeze"
            && buf[..n]
                .chunks_exact(4)
                .any(|b| !f32::from_le_bytes(b.try_into().unwrap()).is_finite())
        {
            return Err(bad());
        }
        hash.update(&buf[..n]);
        left -= n as u64;
    }
    if file.metadata()?.len() != size || hash.finalize().to_hex().as_str() != key {
        return Err(bad());
    }
    Ok(())
}

pub(super) fn verified(path: &Path, hash: &str, rate: u32, frames: usize) -> Result<()> {
    if path.is_symlink() || !path.is_file() {
        return Err(Error::new(
            "E_PERMISSION",
            "assets",
            "Expected a regular WAV",
        ));
    }
    let (stored_rate, pcm) = audio::read(path)?;
    if stored_rate != rate || pcm.len() != frames || pcm_hash(rate, &pcm).to_string() != hash {
        return Err(Error::new(
            "E_CONFLICT",
            "assets",
            format!("PCM mismatch for {hash}"),
        ));
    }
    Ok(())
}

impl Inventory {
    // Only a print matching this arrangement must span its entire timeline.
    // Historical or preset-only prints can have a different duration.
    pub fn include_current(&mut self, p: &Project) -> Result<()> {
        self.include(p)?;
        if p.devices.values().any(|d| !d.bypass && d.frozen.is_some()) {
            let key = p.freeze_key();
            let frames = p.tempo_map()?.frame_at(alujo_time::Tick(p.end_tick())).0;
            for device in p.devices.values().filter(|d| !d.bypass) {
                if let Some(f) = &device.frozen
                    && f.key == key
                {
                    let bytes = u64::try_from(frames)
                        .ok()
                        .and_then(|n| n.checked_mul(8))
                        .ok_or_else(|| Error::new("E_VERIFY", "freeze", "Invalid print length"))?;
                    self.current_prints.insert(f.pcm.clone(), bytes);
                }
            }
        }
        Ok(())
    }

    pub fn include(&mut self, p: &Project) -> Result<()> {
        for (key, asset) in &p.assets {
            let meta = (asset.rate, asset.frames);
            if !digest(key)
                || self
                    .wavs
                    .insert(key.clone(), meta)
                    .is_some_and(|old| old != meta)
            {
                return Err(Error::new(
                    "E_VERIFY",
                    "assets",
                    format!("Invalid or inconsistent WAV metadata {key}"),
                ));
            }
        }
        for file in p
            .assets
            .values()
            .map(|a| a.original.as_str())
            .chain(p.origins.values().filter_map(|v| v["original"].as_str()))
            .filter(|s| !s.is_empty())
        {
            if !file
                .strip_prefix("originals/")
                .and_then(|s| s.split_once('.'))
                .is_some_and(|(hash, ext)| {
                    digest(hash)
                        && !ext.is_empty()
                        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                })
            {
                return Err(Error::new(
                    "E_VERIFY",
                    "originals",
                    format!("Invalid original {file}"),
                ));
            }
            self.originals.insert(file.to_owned());
        }
        for d in p.devices.values().chain(p.presets.values()) {
            if let Some(key) = d.plugin.as_ref().and_then(|r| r.state.as_ref()) {
                self.states.insert(key.clone());
            }
            if let Some(f) = &d.frozen {
                self.prints.insert(f.pcm.clone());
            }
        }
        Ok(())
    }
    pub fn originals(&self) -> impl Iterator<Item = &str> {
        self.originals.iter().map(String::as_str)
    }

    /// Hold the project writer lock while detaching WAVs from the cache.
    pub fn collect(&self, root: &Path) -> Result<Value> {
        cache::materialize(root, self, cache::location().as_deref())
    }

    pub fn counts(&self) -> Value {
        json!({"wavs":self.wavs.len(),"originals":self.originals.len(),"plugin_states":self.states.len(),"prints":self.prints.len()})
    }
    pub(super) fn check_support(&self, root: &Path) -> Result<()> {
        for (kind, keys, limit) in [
            ("plugin", &self.states, 1_048_576),
            ("freeze", &self.prints, 1_000_000_000),
        ] {
            for key in keys {
                if !digest(key) {
                    return Err(Error::new("E_VERIFY", "assets", "Invalid device asset key"));
                }
                let path = local(root, "assets", &format!("{key}.{kind}"))?;
                let expected = if kind == "freeze" {
                    self.current_prints.get(key).copied()
                } else {
                    None
                };
                check_bytes(&path, key, kind, limit, expected)?;
            }
        }
        for file in &self.originals {
            let name = file.strip_prefix("originals/").unwrap();
            let (key, _) = name.split_once('.').unwrap();
            check_bytes(
                &local(root, "originals", name)?,
                key,
                "originals",
                512 * 1024 * 1024,
                None,
            )?;
        }
        Ok(())
    }
    pub fn verify(&self, root: &Path) -> Result<()> {
        self.check_support(root)?;
        for (key, &(rate, frames)) in &self.wavs {
            let file = local(root, "assets", &format!("{key}.wav"))?;
            verified(&file, key, rate, frames).map_err(|e| {
                Error::new("E_VERIFY", "assets", format!("WAV {key}: {}", e.message))
            })?;
        }
        Ok(())
    }
}
