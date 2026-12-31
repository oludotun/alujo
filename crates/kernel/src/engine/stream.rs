//! Immutable PCM pages. Only the loader touches files for a live graph.
//! Page digests bind every refill to the PCM verified during preparation.
use super::*;
use crate::audio::ClipReader;
use crossbeam_queue::ArrayQueue;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst},
};
const EMPTY: usize = usize::MAX;
const SLOTS: usize = 8;
struct Page {
    index: AtomicUsize,
    samples: Vec<AtomicU64>,
}
fn pack([a, b]: Stereo) -> u64 {
    u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32)
}
fn unpack(v: u64) -> Stereo {
    [f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32)]
}
struct Cache {
    pages: Vec<Page>,
    size: usize,
    length: usize,
    first: Vec<Stereo>,
    pending: ArrayQueue<usize>,
    requested: [AtomicUsize; SLOTS],
    misses: Arc<AtomicUsize>,
}
impl Cache {
    fn request(&self, page: usize) {
        if page.saturating_mul(self.size) >= self.length {
            return;
        }
        let slot = page % SLOTS;
        if self.pages[slot].index.load(SeqCst) != page
            && self.requested[slot]
                .compare_exchange(EMPTY, page, SeqCst, SeqCst)
                .is_ok()
            && self.pending.push(page).is_err()
        {
            self.requested[slot].store(EMPTY, SeqCst);
        }
    }
    fn get(&self, i: usize, reverse: bool) -> Option<Stereo> {
        let page = i / self.size;
        if i.is_multiple_of(128) {
            for j in 1..=4 {
                let next = if reverse {
                    page.saturating_sub(j)
                } else {
                    page + j
                };
                self.request(next);
            }
        }
        if let Some(&v) = self.first.get(i) {
            return Some(v);
        }
        let slot = &self.pages[page % SLOTS];
        if slot.index.load(SeqCst) == page {
            let value = slot.samples[i % self.size].load(SeqCst);
            if slot.index.load(SeqCst) == page {
                return Some(unpack(value));
            }
        }
        self.request(page);
        None
    }
}
struct Loader {
    reader: ClipReader,
    cache: Arc<Cache>,
    checks: Vec<blake3::Hash>,
    buf: Vec<Stereo>,
}
impl Loader {
    fn fill(&mut self, page: usize) -> Result<()> {
        let n = self
            .reader
            .read((page * self.cache.size) as u64, &mut self.buf)?;
        if crate::pcm_hash(self.reader.rate(), &self.buf[..n]) != self.checks[page] {
            return Err(Error::new(
                "E_VERIFY",
                "audio",
                "PCM changed during playback",
            ));
        }
        let slot = &self.cache.pages[page % SLOTS];
        slot.index.store(EMPTY, SeqCst);
        for (dest, &v) in slot.samples.iter().zip(&self.buf[..n]) {
            dest.store(pack(v), SeqCst);
        }
        slot.index.store(page, SeqCst);
        Ok(())
    }
}
pub(super) struct Pcm {
    pub(super) ram: Vec<Stereo>,
    pages: Option<Arc<Cache>>,
    offline: Option<Mutex<Loader>>,
}
impl Pcm {
    pub(super) fn memory(ram: Vec<Stereo>) -> Arc<Self> {
        Arc::new(Self {
            ram,
            pages: None,
            offline: None,
        })
    }
    pub(super) fn len(&self) -> usize {
        self.pages.as_ref().map_or(self.ram.len(), |p| p.length)
    }
    pub(super) fn miss(&self) {
        if let Some(c) = &self.pages {
            c.misses.fetch_add(1, SeqCst);
        }
    }
    pub(super) fn sample(&self, i: usize, reverse: bool) -> Option<Stereo> {
        let Some(cache) = &self.pages else {
            return self.ram.get(i).copied();
        };
        if i >= cache.length {
            return None;
        }
        if let Some(x) = cache.get(i, reverse) {
            return Some(x);
        }
        if let Some(lock) = &self.offline {
            let mut loader = lock.lock().ok()?;
            loader.fill(i / cache.size).ok()?;
            return cache.get(i, reverse);
        }
        None
    }
}
pub(super) struct Bank {
    pub(super) files: Map<Arc<Pcm>>,
    pub(super) warp_budget: usize,
    loaders: Vec<Loader>,
    live: bool,
    pub(super) misses: Arc<AtomicUsize>,
}
impl Bank {
    pub(super) fn new(live: bool) -> Self {
        Self {
            files: Map::new(),
            warp_budget: 0,
            loaders: vec![],
            live,
            misses: Arc::default(),
        }
    }
    pub(super) fn load(&mut self, path: &Path, key: &str, rate: u32, n: usize) -> Result<Arc<Pcm>> {
        let mut reader = ClipReader::open(path)?;
        if reader.frames() != n as u64 || reader.rate() != rate {
            return Err(Error::new("E_VERIFY", key, "Asset length or rate changed"));
        }
        let size = rate as usize / 8;
        let mut buf = vec![[0.; 2]; size];
        let mut hash = blake3::Hasher::new();
        hash.update(&rate.to_le_bytes())
            .update(&2u32.to_le_bytes())
            .update(&(n as u64).to_le_bytes());
        let mut checks = vec![];
        let mut first = vec![];
        let mut encoded = Vec::with_capacity(size * 8);
        for start in (0..n).step_by(size) {
            let count = reader.read(start as u64, &mut buf)?;
            let page = &buf[..count];
            encoded.clear();
            for &s in page.iter().flatten() {
                encoded.extend((if s == 0. { 0. } else { s }).to_le_bytes());
            }
            hash.update(&encoded);
            checks.push(crate::pcm_hash(rate, page));
            first.extend_from_slice(&page[..count.min((rate as usize / 5).saturating_sub(start))]);
        }
        if hash.finalize().to_hex().as_str() != key {
            return Err(Error::new("E_VERIFY", key, "Asset digest differs"));
        }
        let cache = Arc::new(Cache {
            pages: (0..SLOTS)
                .map(|_| Page {
                    index: AtomicUsize::new(EMPTY),
                    samples: (0..size).map(|_| AtomicU64::new(0)).collect(),
                })
                .collect(),
            size,
            length: n,
            first,
            pending: ArrayQueue::new(SLOTS),
            requested: std::array::from_fn(|_| AtomicUsize::new(EMPTY)),
            misses: self.misses.clone(),
        });
        let mut loader = Loader {
            reader,
            checks,
            cache: cache.clone(),
            buf,
        };
        for i in 0..SLOTS.min(loader.checks.len()) {
            loader.fill(i)?;
        }
        let offline = if self.live {
            self.loaders.push(loader);
            None
        } else {
            Some(Mutex::new(loader))
        };
        let data = Arc::new(Pcm {
            ram: vec![],
            pages: Some(cache),
            offline,
        });
        self.files.insert(key.into(), data.clone());
        Ok(data)
    }
    /// Load the active seek window before the first callback.
    pub(super) fn prime(&mut self, pcm: &Pcm, start: usize, reverse: bool) -> Result<()> {
        let Some(cache) = pcm.pages.as_ref() else {
            return Ok(());
        };
        let Some(loader) = self
            .loaders
            .iter_mut()
            .find(|l| Arc::ptr_eq(&l.cache, cache))
        else {
            return Ok(());
        };
        for i in 0..5 {
            let page = start / cache.size;
            let page = if reverse {
                page.saturating_sub(i)
            } else {
                page + i
            };
            if page >= loader.checks.len() {
                break;
            }
            if cache.pages[page % SLOTS].index.load(SeqCst) != page {
                loader.fill(page)?;
            }
        }
        Ok(())
    }
    pub(super) fn start(self) -> Result<()> {
        if self.loaders.is_empty() {
            return Ok(());
        }
        let mut loaders = self.loaders;
        std::thread::Builder::new()
            .name("clip-reader".into())
            .spawn(move || {
                loop {
                    let mut work = false;
                    loaders.retain_mut(|l| {
                        if Arc::strong_count(&l.cache) == 1 {
                            return false;
                        }
                        if let Some(page) = l.cache.pending.pop() {
                            work = true;
                            if l.fill(page).is_err() {
                                l.cache.misses.fetch_add(1, SeqCst);
                            }
                            l.cache.requested[page % SLOTS].store(EMPTY, SeqCst);
                        }
                        true
                    });
                    if loaders.is_empty() {
                        return;
                    }
                    if !work {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                }
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refill_and_reverse_seek_return_verified_frames() {
        let root = std::env::temp_dir().join(format!("alujo-page-{}.wav", std::process::id()));
        let v: Vec<_> = (0..30000).map(|i| [i as f32 / 32768.; 2]).collect();
        let key = crate::pcm_hash(8000, &v).to_string();
        crate::audio::write(&root, 8000, &v, 32, 0).unwrap();
        let mut bank = Bank::new(true);
        let data = bank.load(&root, &key, 8000, v.len()).unwrap();
        assert_eq!(data.sample(17000, false), None);
        bank.prime(&data, 17999, true).unwrap();
        assert_eq!(data.sample(17000, true), Some(v[17000]));
        drop(bank);
        drop(data);
        let mut bank = Bank::new(false);
        let data = bank.load(&root, &key, 8000, v.len()).unwrap();
        for i in [24900, 7001, 23789, 15555, 0] {
            assert_eq!(data.sample(i, false), Some(v[i]));
        }
        drop(data);
        drop(bank);
        std::fs::remove_file(root).unwrap();
    }
    #[test]
    #[ignore = "paced file test, uses 230 MB of temporary storage"]
    #[allow(
        clippy::disallowed_types,
        clippy::disallowed_methods,
        reason = "Only the external test clock paces reads"
    )]
    fn paced_200_files() {
        use std::time::{Duration, Instant};
        let root = std::env::temp_dir().join(format!("alujo-streams-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let mut bank = Bank::new(true);
        let mut files = vec![];
        let signal = |ch: usize, i: usize| [(i % 997) as f32 / 1024., ch as f32 / 256.];
        let rate = 48000;
        for ch in 0..200 {
            let v: Vec<_> = (0..3 * rate).map(|i| signal(ch, i)).collect();
            let path = root.join(format!("{ch}.wav"));
            crate::audio::write(&path, rate as u32, &v, 32, 0).unwrap();
            let key = crate::pcm_hash(rate as u32, &v).to_string();
            files.push(bank.load(&path, &key, rate as u32, v.len()).unwrap());
        }
        bank.start().unwrap();
        let start = Instant::now();
        let mut missing = 0;
        for i in (0..rate * 3).step_by(128) {
            for (ch, pcm) in files.iter().enumerate() {
                for j in i..i + 128 {
                    match pcm.sample(j, false) {
                        Some(x) => assert_eq!(x, signal(ch, j)),
                        None => missing += 1,
                    }
                }
            }
            let target = Duration::from_secs_f64((i + 128) as f64 / rate as f64);
            if let Some(d) = target.checked_sub(start.elapsed()) {
                std::thread::sleep(d);
            }
        }
        let elapsed = start.elapsed();
        eprintln!("200 stereo files • 28,800,000 frames • {elapsed:?} • missing {missing}");
        drop(files);
        std::thread::sleep(Duration::from_millis(100));
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(missing, 0);
        assert!(elapsed < Duration::from_millis(3100));
    }
}
