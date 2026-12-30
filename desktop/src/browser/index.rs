//! Catalogue audio files on a worker. Scans can be cancelled when a user
//! changes the roots. Search never decodes samples, even for a huge folder.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
};

pub(super) const AUDIO: &[&str] = &["wav", "wave", "aiff", "aif", "rf64", "mp3", "flac", "ogg"];
pub(super) const OTHER: &[&str] = &["mid", "midi", "sfz", "sf2"];

#[derive(Default)]
pub(super) struct Index {
    pub paths: Vec<String>,
    pub errors: usize,
}

pub(super) struct Scan {
    counter: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Index>,
}
impl Scan {
    pub fn run(roots: BTreeSet<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let counter = Arc::new(AtomicUsize::default());
        let cancel = Arc::new(AtomicBool::default());
        let progress = counter.clone();
        let stop = cancel.clone();
        std::thread::spawn(move || {
            let mut results = Index::default();
            let mut seen = BTreeSet::new();
            let mut stack: Vec<_> = roots.into_iter().collect();
            while let Some(folder) = stack.pop() {
                if stop.load(Relaxed) {
                    return;
                }
                let Ok(absolute) = folder.canonicalize() else {
                    results.errors += 1;
                    continue;
                };
                if !seen.insert(absolute) {
                    continue;
                }
                let Ok(entries) = folder.read_dir() else {
                    results.errors += 1;
                    continue;
                };
                for item in entries {
                    if stop.load(Relaxed) {
                        return;
                    }
                    let Ok(entry) = item else {
                        results.errors += 1;
                        continue;
                    };
                    let Ok(kind) = entry.file_type() else {
                        results.errors += 1;
                        continue;
                    };
                    if kind.is_dir() {
                        stack.push(entry.path());
                        continue;
                    }
                    if !kind.is_file() {
                        continue;
                    }
                    let path = entry.path();
                    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if !AUDIO
                        .iter()
                        .chain(OTHER)
                        .any(|e| ext.eq_ignore_ascii_case(e))
                    {
                        continue;
                    }
                    if let Ok(path) = path.into_os_string().into_string() {
                        results.paths.push(path);
                        progress.store(results.paths.len(), Relaxed);
                    } else {
                        results.errors += 1;
                    }
                }
            }
            results.paths.sort_unstable();
            let _ = tx.send(results);
        });
        Self {
            counter,
            cancel,
            rx,
        }
    }
    pub fn count(&self) -> usize {
        self.counter.load(Relaxed)
    }
    pub fn finish(&self) -> Option<Index> {
        self.rx.try_recv().ok()
    }
}
impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed)
    }
}

pub(super) type Results = mpsc::Receiver<Vec<usize>>;
pub(super) fn filter(
    index: Arc<Index>,
    q: String,
    tags: BTreeMap<String, String>,
    limit: Option<BTreeSet<String>>,
) -> Results {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let terms: Vec<_> = q.split_whitespace().collect();
        let mut hits = vec![];
        for (i, path) in index.paths.iter().enumerate() {
            if limit.as_ref().is_some_and(|f| !f.contains(path)) {
                continue;
            }
            if !terms.is_empty() {
                let lower = path.to_lowercase();
                let tag = tags.get(path).map(|t| t.to_lowercase()).unwrap_or_default();
                if !terms.iter().all(|t| lower.contains(*t) || tag.contains(*t)) {
                    continue;
                }
            }
            hits.push(i);
        }
        let _ = tx.send(hits);
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_worker_filters_files_and_collection() {
        let dir = std::env::temp_dir().join(format!("alujo-index-{}", getrandom::u64().unwrap()));
        let nested = dir.join("one");
        std::fs::create_dir_all(&nested).unwrap();
        let count = if std::env::var_os("ALUJO_INDEX_100K").is_some() {
            100000
        } else {
            100
        };
        for i in 0..count {
            std::fs::File::create(nested.join(format!("clip_{i}.WAV"))).unwrap();
        }
        std::fs::File::create(nested.join("ignore.txt")).unwrap();
        let now = std::time::Instant::now();
        let scan = Scan::run([dir.clone(), nested.clone()].into_iter().collect());
        let result = Arc::new(
            scan.rx
                .recv_timeout(std::time::Duration::from_secs(120))
                .unwrap(),
        );
        eprintln!(
            "Indexed {} files in {:?}",
            result.paths.len(),
            now.elapsed()
        );
        assert_eq!(result.paths.len(), count);
        assert_eq!(result.errors, 0);
        let name = result.paths[7].clone();
        let tags = [(name.clone(), "Soft".to_string())].into_iter().collect();
        assert_eq!(
            filter(result.clone(), "clip soft".into(), tags, None)
                .recv()
                .unwrap(),
            [7]
        );
        let items = [name].into_iter().collect();
        assert_eq!(
            filter(result, "".into(), BTreeMap::new(), Some(items))
                .recv()
                .unwrap(),
            [7]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
