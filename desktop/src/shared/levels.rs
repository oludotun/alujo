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
const WORDS: usize = 2 + CAPACITY * FIELDS.len();
const FRAMES: usize = 3;
const BYTES: usize = WORDS * FRAMES * 8;

pub(super) struct Ring(MmapRaw);
impl Ring {
    fn map(file: &fs::File) -> Option<Self> {
        if file.metadata().ok()?.len() != BYTES as u64 {
            return None;
        }
        let raw = MmapRaw::map_raw(file).ok()?;
        (raw.len() == BYTES && raw.as_ptr().cast::<AtomicU64>().is_aligned()).then_some(Self(raw))
    }
    pub fn open(root: &Path) -> Option<Self> {
        let path = wire::endpoint(root).ok()?.with_extension("meters-v1");
        let file = OpenOptions::new().read(true).write(true).open(path).ok()?;
        Self::map(&file)
    }
    fn word(&self, index: usize) -> &AtomicU64 {
        assert!(index < FRAMES * WORDS);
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
            || self.word(offset).load(SeqCst) != seq
            || self.word(offset + 1).load(SeqCst) != (tracks.len() + 1) as u64
        {
            return None;
        }
        let mut out = json!({});
        let mut ids: Vec<_> = tracks.keys().map(String::as_str).collect();
        ids.sort_unstable();
        for (row, id) in ids.into_iter().chain(["master"]).enumerate() {
            let mut record = json!({});
            for (field, key) in FIELDS.iter().enumerate() {
                let bits = self
                    .word(offset + 2 + row * FIELDS.len() + field)
                    .load(SeqCst);
                let value = f64::from_bits(bits);
                if !value.is_finite() {
                    return None;
                }
                record[*key] = json!(value);
            }
            out[id] = record;
        }
        // A writer wrapping during the copy invalidates this entire sample.
        (self.word(offset).load(SeqCst) == seq).then_some(out)
    }
}

pub(super) struct Publisher {
    ring: Ring,
    path: PathBuf,
    seq: u64,
}
impl Publisher {
    pub fn create(root: &Path) -> Option<Self> {
        let path = wire::endpoint(root).ok()?.with_extension("meters-v1");
        // The caller holds the exclusive project lock. Unlink any leftover
        // name without altering pages still mapped by a reconnecting UI.
        let _ = fs::remove_file(&path);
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
            seq: 0,
        })
    }
    pub fn publish(&mut self, project: &Project, meters: &Value) -> Option<u64> {
        let len = project.tracks.len() + 1;
        if len > CAPACITY || meters.as_object()?.len() != len {
            return None;
        }
        self.seq = self.seq.wrapping_add(1).max(1);
        let offset = self.seq as usize % FRAMES * WORDS;
        self.ring.word(offset).store(0, SeqCst);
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
                    .word(offset + 2 + row * FIELDS.len() + field)
                    .store(bits, SeqCst);
            }
        }
        self.ring.word(offset).store(self.seq, SeqCst);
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
        let reader = Ring::open(&root).unwrap();
        let level = json!({"left":0.5,"right":0.4,"peak":0.5,"load":15.1,"rms":0.3});
        let mut meters = json!({"master":level,"trk_b":level,"trk_a":level});
        meters["trk_a"]["left"] = json!(0.125);
        assert_eq!(writer.publish(&p, &Value::Null), None);
        let first = writer.publish(&p, &meters).unwrap();
        assert_eq!(reader.read(first, tracks).unwrap(), meters);
        for i in 1..=FRAMES {
            meters["master"]["load"] = json!(i as f64);
            let seq = writer.publish(&p, &meters).unwrap();
            assert_eq!(reader.read(seq, tracks).unwrap(), meters);
        }
        assert!(reader.read(first, tracks).is_none());
        meters["trk_b"]["peak"] = Value::Null;
        assert_eq!(writer.publish(&p, &meters), None);
        assert!(reader.read(writer.seq, tracks).is_none());
        drop(writer);
        assert!(Ring::open(&root).is_none());
        fs::remove_dir(&root).unwrap();
    }
}
