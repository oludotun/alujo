//! Latest-only peak/RMS transport. Only the engine writes. Journal data and
//! routing never depend on the contents or availability of this mapping.
use super::*;
use memmap2::MmapRaw;
use std::{
    fs::{self, OpenOptions},
    sync::atomic::{AtomicU64, Ordering::SeqCst},
};

const CAPACITY: usize = 4096; // including master
const FIELDS: [&str; 5] = ["left", "right", "peak", "rms", "load"];
const WORDS: usize = 4 + CAPACITY * FIELDS.len();
const FRAMES: usize = 3;
const BYTES: usize = (WORDS * FRAMES + 1) * 8;

pub(super) struct Ring(MmapRaw);
impl Ring {
    fn map(file: &fs::File) -> Option<Self> {
        if file.metadata().ok()?.len() != BYTES as u64 {
            return None;
        }
        let raw = MmapRaw::map_raw(file).ok()?;
        (raw.len() == BYTES && raw.as_ptr().cast::<AtomicU64>().is_aligned()).then_some(Self(raw))
    }
    pub fn open(root: &Path, id: &str) -> Option<Self> {
        if id.len() != 32 || !id.bytes().all(|x| x.is_ascii_hexdigit()) {
            return None;
        }
        let path = wire::endpoint(root)
            .ok()?
            .with_extension(format!("meters-{id}"));
        let file = fs::File::open(path).ok()?;
        if file.metadata().ok()?.len() != BYTES as u64 {
            return None;
        }
        let raw = memmap2::MmapOptions::new().map_raw_read_only(&file).ok()?;
        (raw.len() == BYTES && raw.as_ptr().cast::<AtomicU64>().is_aligned()).then_some(Self(raw))
    }
    fn load(&self, index: usize) -> u64 {
        assert!(index <= FRAMES * WORDS);
        // SAFETY: only native aligned 64-bit loads on our x64/arm64 targets.
        // No mutable reference or read-modify-write on the read-only view.
        // The private mapping is always full sized and never truncated.
        unsafe { (&*self.0.as_ptr().cast::<AtomicU64>().add(index)).load(SeqCst) }
    }
    pub fn latest(&self, revision: u64, doc: &Value, status: &mut Value) -> bool {
        let seq = self.load(FRAMES * WORDS);
        if seq == 0 {
            return false;
        }
        let base = seq as usize % FRAMES * WORDS;
        if self.load(base + 2) != revision {
            return false;
        }
        let tick = self.load(base + 3);
        let Some(tracks) = doc["tracks"].as_object() else {
            return false;
        };
        let Some(levels) = self.read(seq, tracks) else {
            return false;
        };
        status["tick"] = tick.into();
        status["meters"] = levels;
        true
    }
    fn word(&mut self, index: usize) -> &AtomicU64 {
        assert!(index <= FRAMES * WORDS);
        // SAFETY: the page-aligned mapping outlives the returned reference.
        // Each in-bounds word starts at a multiple of eight and is accessed
        // exclusively through atomics. Never truncate a published mapping,
        // even after a crash. A replacement gets a fresh file identity.
        unsafe { AtomicU64::from_ptr(self.0.as_mut_ptr().cast::<u64>().add(index)) }
    }
    pub fn read(&self, seq: u64, tracks: &serde_json::Map<String, Value>) -> Option<Value> {
        let offset = seq as usize % FRAMES * WORDS;
        if seq == 0
            || tracks.len() >= CAPACITY
            || self.load(offset) != seq
            || self.load(offset + 1) != (tracks.len() + 1) as u64
        {
            return None;
        }
        let mut out = json!({});
        let mut ids: Vec<_> = tracks.keys().map(String::as_str).collect();
        ids.sort_unstable();
        for (row, id) in ids.into_iter().chain(["master"]).enumerate() {
            let mut record = json!({});
            for (field, key) in FIELDS.iter().enumerate() {
                let bits = self.load(offset + 4 + row * FIELDS.len() + field);
                let value = f64::from_bits(bits);
                if !value.is_finite() {
                    return None;
                }
                record[*key] = json!(value);
            }
            out[id] = record;
        }
        // A writer wrapping during the copy invalidates this entire sample.
        (self.load(offset) == seq).then_some(out)
    }
}

pub(super) struct Publisher {
    ring: Ring,
    path: PathBuf,
    pub id: String,
    seq: u64,
}
impl Publisher {
    pub fn create(root: &Path) -> Option<Self> {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).ok()?;
        let id = format!("{:032x}", u128::from_le_bytes(nonce));
        let endpoint = wire::endpoint(root).ok()?;
        let path = endpoint.with_extension(format!("meters-{id}"));
        // The project lock excludes another publisher. Clear only stale
        // mappings for this endpoint. A surviving UI may still map one.
        let prefix = format!("{}.meters-", endpoint.file_name()?.to_str()?);
        for entry in fs::read_dir(endpoint.parent()?).ok()?.flatten() {
            if let Some(tag) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.strip_prefix(&prefix))
                && tag.len() == 32
                && tag.bytes().all(|c| c.is_ascii_hexdigit())
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .ok()?;
        file.set_len(BYTES as u64).ok()?;
        Some(Self {
            ring: Ring::map(&file)?,
            path,
            id,
            seq: 0,
        })
    }
    pub fn publish(
        &mut self,
        project: &Project,
        revision: u64,
        tick: u64,
        meters: &Value,
    ) -> Option<u64> {
        let len = project.tracks.len() + 1;
        if len > CAPACITY || meters.as_object()?.len() != len {
            return None;
        }
        self.seq = self.seq.wrapping_add(1).max(1);
        let offset = self.seq as usize % FRAMES * WORDS;
        self.ring.word(offset).store(0, SeqCst);
        self.ring.word(offset + 2).store(revision, SeqCst);
        self.ring.word(offset + 3).store(tick, SeqCst);
        self.ring.word(offset + 1).store(len as u64, SeqCst);
        for (row, id) in project
            .tracks
            .keys()
            .map(String::as_str)
            .chain(["master"])
            .enumerate()
        {
            let record = meters.get(id)?;
            for (field, key) in FIELDS.iter().enumerate() {
                let bits = record[*key].as_f64()?.to_bits();
                self.ring
                    .word(offset + 4 + row * FIELDS.len() + field)
                    .store(bits, SeqCst);
            }
        }
        self.ring.word(offset).store(self.seq, SeqCst);
        self.ring.word(FRAMES * WORDS).store(self.seq, SeqCst);
        Some(self.seq)
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_views_drop_stale_and_incomplete_frames() {
        let root = std::env::temp_dir().join(format!("alujo-ring-{}", getrandom::u64().unwrap()));
        fs::create_dir(&root).unwrap();
        let mut p = Project::default();
        p.tracks.insert("trk_a".into(), Default::default());
        p.tracks.insert("trk_b".into(), Default::default());
        let doc = json!(p);
        let tracks = doc["tracks"].as_object().unwrap();
        let mut writer = Publisher::create(&root).unwrap();
        let reader = Ring::open(&root, &writer.id).unwrap();
        let level = json!({"left":0.5,"right":0.4,"peak":0.5,"load":15.1,"rms":0.3});
        let mut meters = json!({"master":level,"trk_b":level,"trk_a":level});
        meters["trk_a"]["left"] = json!(0.125);
        assert_eq!(writer.publish(&p, 7, 123, &Value::Null), None);
        let first = writer.publish(&p, 7, 123, &meters).unwrap();
        assert_eq!(reader.read(first, tracks).unwrap(), meters);
        for i in 1..=FRAMES {
            meters["master"]["load"] = json!(i as f64);
            let seq = writer.publish(&p, 7, 123, &meters).unwrap();
            assert_eq!(reader.read(seq, tracks).unwrap(), meters);
        }
        assert!(reader.read(first, tracks).is_none());
        meters["trk_b"]["peak"] = Value::Null;
        assert_eq!(writer.publish(&p, 7, 123, &meters), None);
        assert!(reader.read(writer.seq, tracks).is_none());
        let mut status = json!({});
        assert!(reader.latest(7, &doc, &mut status));
        assert_eq!(status["tick"], 123);
        assert!(!reader.latest(8, &doc, &mut status));
        let old = writer.id.clone();
        drop(writer);
        let second = Publisher::create(&root).unwrap();
        assert_ne!(old, second.id);
        assert!(Ring::open(&root, &second.id).is_some());
        assert!(Ring::open(&root, "../bad").is_none());
        drop(reader);
        drop(second);
        fs::remove_dir(&root).unwrap();
    }
}
