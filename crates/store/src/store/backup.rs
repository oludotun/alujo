//! Backup verification must not acquire a writer lock, repair a log, rewrite a
//! snapshot, load a plugin, restore from cache, or place a recording.
use super::*;
use alujo_formats::formats::media::Inventory;
use std::collections::BTreeSet;

// Rebuild just the fields that carry media. Apply a complete revision before
// collecting references, including nested edits to device and preset state.
pub(super) fn inventory(entries: &[Entry], current: &Project) -> Result<Inventory> {
    let mut media = Inventory::default();
    media.include_current(current)?;
    let mut doc = json!(Project::default());
    for entry in entries {
        let mut changed = false;
        for change in &entry.changes {
            if matches!(
                change.path.first().map(String::as_str),
                Some("assets" | "origins" | "devices" | "presets")
            ) {
                change.apply(&mut doc)?;
                changed = true;
            }
        }
        if changed {
            media.include(&serde_json::from_value(doc.clone())?)?;
        }
    }
    Ok(media)
}

fn regular(path: &Path) -> Result<File> {
    if path.is_symlink() || !path.is_file() {
        return Err(Error::new("E_ASSET_MISSING", "backup", path.display()));
    }
    Ok(File::open(path)?)
}

impl Store {
    /// Strict offline check, including historical media and raw takes.
    pub fn verify_backup(root: &Path) -> Result<Value> {
        let mut log = regular(&root.join("ops.jsonl"))?;
        let mut bytes = vec![];
        log.read_to_end(&mut bytes)?;
        let mut entries = vec![];
        if read_entries(&bytes, &mut entries)? != bytes.len() {
            return Err(verification(
                "ops.jsonl",
                "Uncommitted tail. Recover on a copy.",
            ));
        }
        let snapshot_path = root.join("project.json");
        let snapshot = if snapshot_path.is_symlink() || snapshot_path.try_exists()? {
            Some(
                serde_json::from_reader::<_, Snapshot>(regular(&snapshot_path)?)
                    .map_err(|e| verification("project.json", e))?,
            )
        } else {
            None
        };
        let mut project = OpenProject::default();
        let mut media = Inventory::default();
        let mut recorded = Vec::new();
        for entry in &entries {
            restore(&mut project, entry)?;
            if let Some(snap) = &snapshot
                && snap.revision == entry.revision
                && (snap.checksum != entry.checksum || snap.project != *project)
            {
                return Err(verification(
                    "project.json",
                    "Snapshot does not match journal",
                ));
            }
            if !entry.changes.is_empty() {
                media.include(&project)?;
            }
            for op in &entry.ops {
                if op["op"] == "record.commit"
                    && let Some(id) = op["report"]["session"].as_str()
                {
                    recorded.push((id, project.sample_rate, &op["report"]));
                }
            }
        }
        let head = entries.last().unwrap();
        if snapshot
            .as_ref()
            .is_some_and(|s| s.revision > head.revision)
        {
            return Err(verification("project.json", "Snapshot ahead of journal"));
        }
        media.include_current(&project)?;
        media.verify(root)?;
        let takes = recordings(root)?;
        for (id, rate, report) in recorded {
            let take = takes
                .get(id)
                .ok_or_else(|| Error::new("E_ASSET_MISSING", "recording", id))?;
            if take.rate != rate
                || report["inputs"] != json!(take.inputs)
                || report["frames"] != take.frames
            {
                return Err(verification(
                    "recording",
                    format!("Take {id} differs from journal"),
                ));
            }
        }
        // Older journals have no raw PCM digest. Bind each normalized take
        // ID to its verified manifest so swaps are visible across restores.
        let manifests: Map<_> = takes
            .iter()
            .map(|(id, t)| (id.clone(), &t.digest))
            .collect();
        let review: Vec<_> = takes
            .iter()
            .filter(|(_, t)| t.stopped)
            .map(|(id, _)| id)
            .collect();
        let mut stale = vec![];
        if project.devices.values().any(|d| d.frozen.is_some()) {
            let key = project.freeze_key();
            for (id, d) in &project.devices {
                if d.frozen.as_ref().is_some_and(|f| f.key != key) {
                    stale.push(id);
                }
            }
        }
        if log.metadata()?.len() != bytes.len() as u64 {
            return Err(verification(
                "ops.jsonl",
                "Journal changed during verification",
            ));
        }
        Ok(json!({"revision":head.revision,"project_hash":head.hash,
            "snapshot_revision":snapshot.map(|s|s.revision),"media":media.counts(),
            "journal_checksum":head.checksum, "recordings_hash":digest(json!(manifests)),
            "raw_takes":takes.len(),"stale_prints":stale,"stopped_takes":review}))
    }
}

struct Take {
    rate: u32,
    inputs: Vec<u16>,
    frames: u64,
    digest: String,
    stopped: bool,
}

fn recordings(root: &Path) -> Result<Map<Take>> {
    let parent = root.join("recording");
    let mut ids = Map::new();
    if parent.is_symlink() {
        return Err(verification("recording", "Linked recording directory"));
    }
    if parent.try_exists()? {
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type()?.is_file()
                && matches!(name.as_str(), ".DS_Store" | "desktop.ini" | "Thumbs.db")
            {
                continue;
            }
            let id = name.strip_prefix("archived-").unwrap_or(&name);
            if !entry.file_type()?.is_dir()
                || !id
                    .strip_prefix("take-")
                    .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                || ids.contains_key(id)
            {
                return Err(verification(
                    "recording",
                    format!("Unexpected recording entry {name}"),
                ));
            }
            let take = check_take(&entry.path())
                .map_err(|e| Error::new(&e.code, "recording", format!("{name}: {}", e.message)))?;
            ids.insert(id.to_owned(), take);
        }
    }
    Ok(ids)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Alignment {
    pub frame: i64,
    pub device: String,
    pub buffer: u64,
    #[serde(default)]
    pub shared_event_output: bool,
    pub output_latency: i64,
    pub cycle: Option<[i64; 2]>,
}
#[derive(Deserialize, Default)]
pub struct Timing {
    pub period: u64,
    pub input_latency: u64,
    pub alignment: Option<Alignment>,
    pub punch: Option<[u64; 3]>,
    pub routes: Vec<String>,
}
impl Timing {
    pub fn valid(&self, rate: u32, inputs: usize, frames: u64) -> bool {
        let limit = u64::from(rate) * 10;
        self.period <= limit
            && self.input_latency <= limit
            && (self.routes.is_empty() || self.routes.len() == inputs)
            && self.alignment.as_ref().is_none_or(|a| {
                (0..=limit as i64).contains(&a.output_latency)
                    && (-192000..=1_000_000_000_000).contains(&a.frame)
                    && a.cycle
                        .is_none_or(|[lo, hi]| lo >= 0 && hi > lo && hi <= 1_000_000_000_000)
            })
            && self.punch.is_none_or(|[tick, head, length]| {
                tick <= 2_000_000_000 && head < frames && length <= frames - head
            })
    }
}
// Strictly require a finalized v2 manifest. Recovery of partial or legacy
// audio is a separate, explicit desktop operation.
fn check_take(dir: &Path) -> Result<Take> {
    let metadata = |name: &str| -> Result<Vec<u8>> {
        let mut bytes = vec![];
        regular(&dir.join(name))?
            .take(65537)
            .read_to_end(&mut bytes)?;
        if bytes.len() > 65536 {
            return Err(verification("recording", "Oversized metadata"));
        }
        Ok(bytes)
    };
    #[derive(Deserialize)]
    struct Session {
        version: u32,
        #[serde(rename = "device")]
        _device: String,
        rate: u32,
        inputs: Vec<u16>,
    }
    #[derive(Deserialize)]
    struct Manifest {
        frames: u64,
        session_blake3: String,
        timing_blake3: String,
        error: Option<String>,
        pcm_blake3: Vec<String>,
    }
    let raw = metadata("session.json")?;
    let invalid = |e: serde_json::Error| verification("recording", e);
    let session: Session = serde_json::from_slice(&raw).map_err(invalid)?;
    let manifest = metadata("result.json")?;
    let result: Manifest = serde_json::from_slice(&manifest).map_err(invalid)?;
    if session.version != 2
        || !(1..=32).contains(&session.inputs.len())
        || session.inputs.contains(&0)
        || session.inputs.iter().collect::<BTreeSet<_>>().len() != session.inputs.len()
        || result.frames == 0
        || result.pcm_blake3.len() != session.inputs.len()
        || result.session_blake3 != blake3::hash(&raw).to_hex().as_str()
    {
        return Err(verification("recording", "Invalid or unverifiable session"));
    }
    let raw = metadata("timing.json")?;
    let timing: Timing = serde_json::from_slice(&raw).map_err(invalid)?;
    if blake3::hash(&raw).to_hex().as_str() != result.timing_blake3
        || !timing.valid(session.rate, session.inputs.len(), result.frames)
    {
        return Err(verification("recording", "Invalid timing metadata"));
    }
    let mut expected = vec![];
    crate::audio::take_header(&mut expected, session.rate, result.frames)?;
    for (input, key) in session.inputs.iter().zip(result.pcm_blake3) {
        let filename = format!("input-{input:02}.wav");
        let mut file = regular(&dir.join(&filename))?;
        let mut header = vec![0; expected.len()];
        let mut hash = blake3::Hasher::new();
        file.read_exact(&mut header)
            .map_err(|_| verification("recording", format!("Damaged {filename} header")))?;
        if header != expected
            || std::io::copy(&mut file, &mut hash)? != result.frames * 4
            || hash.finalize().to_hex().as_str() != key
        {
            return Err(verification("recording", format!("Damaged {filename}")));
        }
    }
    Ok(Take {
        rate: session.rate,
        inputs: session.inputs,
        frames: result.frames,
        digest: blake3::hash(&manifest).to_string(),
        stopped: result.error.is_some(),
    })
}

// Replace one recording by an independently valid take. Per-file checksums
// cannot detect a session from a different input or a different project rate.
#[test]
fn raw_take_must_match_the_committed_session() {
    let root = std::env::temp_dir().join(format!("alujo-raw-binding-{}", std::process::id()));
    let mut store = Store::create(&root, Project::default()).unwrap();
    let id = "take-0000000000000001";
    let dir = root.join("recording").join(id);
    fs::create_dir_all(&dir).unwrap();
    let report = json!({"session":id,"frames":8,"inputs":[1]});
    store.recorded(store.project.clone(), report).unwrap();
    drop(store);
    let timing = br#"{"period":128,"input_latency":0,"routes":[]}"#;
    fs::write(dir.join("timing.json"), timing).unwrap();
    for (rate, input, frames) in [(48000, 1, 8), (44100, 1, 8), (48000, 2, 8), (48000, 1, 9)] {
        let session = json!({"version":2,"device":"test","rate":rate,"inputs":[input]}).to_string();
        let pcm = vec![0; frames as usize * 4];
        let mut file = Vec::new();
        crate::audio::take_header(&mut file, rate, frames).unwrap();
        file.extend(&pcm);
        fs::write(dir.join(format!("input-{input:02}.wav")), file).unwrap();
        fs::write(dir.join("session.json"), &session).unwrap();
        let result = json!({"frames":frames,"session_blake3":blake3::hash(session.as_bytes()).to_string(),
            "timing_blake3":blake3::hash(timing).to_string(),"pcm_blake3":[blake3::hash(&pcm).to_string()]});
        fs::write(dir.join("result.json"), result.to_string()).unwrap();
        check_take(&dir).unwrap();
        let verified = Store::verify_backup(&root);
        if (rate, input, frames) == (48000, 1, 8) {
            assert_eq!(verified.unwrap()["raw_takes"], 1);
        } else {
            assert!(
                verified
                    .unwrap_err()
                    .message
                    .contains("differs from journal")
            );
        }
    }
    fs::remove_dir_all(root).unwrap();
}
