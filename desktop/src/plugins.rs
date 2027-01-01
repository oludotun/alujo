//! Local approvals and state assets. Project data never supplies a library path.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
use alujo_kernel::Stereo;
use alujo_plugin_bridge::{
    Descriptor, Host, MAX_EVENTS, MAX_STATE, Mode, Parameter, Plan, Plugin, Status,
};
use alujo_studio::{engine, model::*, store::atomic};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

const SCANNER_VERSION: u32 = 4;
const N: usize = 128;
const TIMEOUT: Duration = Duration::from_secs(5);
pub fn helper() -> io::Result<PathBuf> {
    #[cfg(test)]
    if let Some(path) = std::env::var_os("ALUJO_TEST_HOST") {
        return Ok(path.into());
    }
    Ok(std::env::current_exe()?
        .with_file_name(format!("alujo-plugin-host{}", std::env::consts::EXE_SUFFIX)))
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub format: String,
    pub hash: String,
    #[serde(default)]
    scanner: u32,
    size: u64,
    modified: u128,
    pub effects: Vec<Descriptor>,
    pub blocked: Option<String>,
}
pub type Catalog = std::collections::BTreeMap<PathBuf, Entry>;
pub fn catalog() -> io::Result<Catalog> {
    let path = home().join("plugins-v2.json");
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Catalog::default()),
        Err(e) => Err(e),
    }
}
fn hash(path: &Path) -> io::Result<String> {
    let mut h = blake3::Hasher::new();
    io::copy(&mut fs::File::open(path)?, &mut h)?;
    Ok(h.finalize().to_hex().to_string())
}
fn format(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
pub fn discover(path: &Path, depth: u8, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if depth > 10 || out.len() >= 4096 {
        return Err(io::Error::other(
            "Scan a smaller folder (up to 4096 files and 10 levels)",
        ));
    }
    let meta = path.symlink_metadata()?;
    if meta.is_symlink() {
        return Ok(());
    }
    if meta.is_dir() {
        #[cfg(windows)]
        if format(path) == "vst3" {
            let target = path
                .join("Contents/x86_64-win")
                .join(path.file_name().unwrap_or_default());
            if target.is_file() {
                out.push(target);
                return Ok(());
            }
        }
        for entry in fs::read_dir(path)? {
            discover(&entry?.path(), depth + 1, out)?
        }
    } else if meta.is_file() && matches!(format(path).as_str(), "clap" | "vst3") {
        out.push(path.into())
    }
    Ok(())
}
pub fn scan(path: &Path, db: &mut Catalog, retry: bool) -> io::Result<Entry> {
    let path = path.canonicalize()?;
    let meta = path.metadata()?;
    let size = meta.len();
    let modified = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let hash = hash(&path)?;
    if !retry
        && let Some(old) = db.get(&path)
        && (old.scanner == SCANNER_VERSION || old.blocked.is_some())
        && old.hash == hash
        && old.size == size
        && old.modified == modified
    {
        return Ok(old.clone());
    }
    let exe = helper()?;
    if !exe.is_file() {
        return Err(io::Error::other(
            "Install alujo-plugin-host beside the desktop application",
        ));
    }
    let mut entry = Entry {
        scanner: SCANNER_VERSION,
        format: format(&path),
        path: path.clone(),
        hash,
        size,
        modified,
        ..Entry::default()
    };
    match Host::scan(&exe, &path) {
        Ok(list) if self::hash(&path).is_ok_and(|h| h == entry.hash) => entry.effects = list,
        Ok(_) => {
            entry.blocked =
                Some("File changed during scan. Retry after the update completes.".into())
        }
        Err(e) => entry.blocked = Some(e.to_string()),
    }
    // Two project windows can scan simultaneously. Merge the one entry
    // under a short file lock, never while the scanner child is running.
    fs::create_dir_all(home())?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(home().join("plugins-v2.lock"))?;
    fs2::FileExt::lock_exclusive(&lock)?;
    let mut current = catalog()?;
    current.insert(path, entry.clone());
    atomic(
        &home().join("plugins-v2.json"),
        &serde_json::to_vec(&current)?,
    )
    .map_err(io::Error::other)?;
    *db = current;
    Ok(entry)
}
pub fn find<'a>(db: &'a Catalog, r: &PluginRef) -> Option<(&'a Entry, &'a Descriptor)> {
    db.values()
        .filter(|e| e.blocked.is_none() && e.hash == r.binary && e.format == r.format)
        .find_map(|e| {
            e.effects
                .iter()
                .find(|d| d.id == r.id && d.valid())
                .map(|d| (e, d))
        })
}
pub fn state(root: &Path, key: &str) -> io::Result<Vec<u8>> {
    if key.len() != 64 || !key.bytes().all(|x| x.is_ascii_hexdigit()) {
        return Err(io::Error::other("Invalid plugin state key"));
    }
    let mut bytes = vec![];
    fs::File::open(root.join(format!("assets/{key}.plugin")))?
        .take(MAX_STATE as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_STATE || blake3::hash(&bytes).to_hex().as_str() != key {
        return Err(io::Error::other("Damaged plugin state"));
    }
    Ok(bytes)
}
fn open(
    db: &Catalog,
    root: &Path,
    rate: u32,
    d: &Device,
    frames: usize,
    mode: Mode,
) -> io::Result<(Host, Vec<Parameter>, bool)> {
    let (plugin, events, supported) = resolve(db, d)?;
    let mut host = Host::start(
        &helper()?,
        Plan {
            rate,
            frames,
            channels: 2,
            chain: vec![plugin],
        },
        mode,
        TIMEOUT,
    )?;
    if let Some(key) = &d.plugin.as_ref().unwrap().state {
        host.restore(&state(root, key)?)?
    }
    Ok((host, events, supported))
}
fn resolve(db: &Catalog, d: &Device) -> io::Result<(Plugin, Vec<Parameter>, bool)> {
    let r = d
        .plugin
        .as_ref()
        .ok_or_else(|| io::Error::other("Missing identity"))?;
    let (e, info) =
        find(db, r).ok_or_else(|| io::Error::other("Scan the original plugin version"))?;
    if info.instrument != r.instrument || r.bus as usize >= info.outputs {
        return Err(io::Error::other("Rescan the original plugin layout"));
    }
    // A rescan can discover the same approved binary at a new path.
    let path = std::iter::once(e)
        .chain(db.values().filter(|other| {
            other.path != e.path
                && other.blocked.is_none()
                && other.hash == r.binary
                && other.format == r.format
                && other.effects.iter().any(|p| p.id == r.id)
        }))
        .find(|candidate| hash(&candidate.path).is_ok_and(|h| h == r.binary))
        .ok_or_else(|| io::Error::other("Plugin binary changed or missing"))?
        .path
        .clone();
    if d.params.len() > MAX_EVENTS {
        return Err(io::Error::other("Too many overrides"));
    }
    let mut events = vec![];
    for (key, &value) in &d.params {
        let p = info
            .params
            .iter()
            .find(|p| p.id.to_string() == *key && (p.min..=p.max).contains(&value))
            .ok_or_else(|| io::Error::other("Unknown parameter or invalid value"))?;
        events.push(Parameter {
            stage: 0,
            frame: 0,
            id: p.id,
            value,
        })
    }
    Ok((
        Plugin {
            bus: r.bus as usize,
            expected_latency: Some(d.latency),
            path,
            id: r.id.clone(),
        },
        events,
        info.state,
    ))
}

/// Validate the proposed edit in a disposable process. Publish the immutable
/// state before the journal references it. A failed edit leaves the old state intact.
pub fn checkpoint(root: &Path, rate: u32, d: Device) -> io::Result<Device> {
    edit_plugin(root, rate, d, false)
}
pub fn edit_plugin(root: &Path, rate: u32, mut d: Device, editor: bool) -> io::Result<Device> {
    let db = catalog()?;
    let (mut host, events, supported) = open(&db, root, rate, &d, N, Mode::Direct)?;
    let status = host.process(
        &[0.; 2 * N],
        &events,
        &mut [0.; 2 * N],
        Instant::now() + TIMEOUT,
    )?;
    if status != Status::Processed {
        return Err(io::Error::other(format!(
            "Plugin failed during edit ({status:?})"
        )));
    }
    if editor {
        let changes = host.editor().map_err(|_| {
            io::Error::other("Editor unavailable or stopped. Use the parameter controls.")
        })?;
        for (id, v) in changes {
            d.params.insert(id.to_string(), v);
        }
        let (_, events, _) = resolve(&db, &d)?;
        if host.process(
            &[0.; 2 * N],
            &events,
            &mut [0.; 2 * N],
            Instant::now() + TIMEOUT,
        )? != Status::Processed
        {
            return Err(io::Error::other("Could not apply editor changes"));
        }
    }
    if supported {
        let data = host.save().map_err(|e| {
            io::Error::new(e.kind(), format!("Saving edited plugin state failed: {e}"))
        })?;
        host.restore(&data).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("Restoring edited plugin state failed: {e}"),
            )
        })?;
        let key = blake3::hash(&data).to_hex().to_string();
        fs::create_dir_all(root.join("assets"))?;
        atomic(&root.join(format!("assets/{key}.plugin")), &data).map_err(io::Error::other)?;
        d.plugin.as_mut().unwrap().state = Some(key);
    }
    host.close()?;
    Ok(d)
}
#[cfg(all(test, windows))]
mod integration;
#[cfg(all(test, windows))]
mod integration_matrix;
mod print;
pub mod repeat;
pub mod sharing;
pub use print::{freeze, freeze_all, freeze_ops, unfreeze_ops};
struct Insert {
    host: Mutex<Host>,
    initial: Vec<Parameter>,
    events: Vec<Parameter>,
    notes: Vec<(usize, Parameter)>,
    held: Vec<engine::PluginNote>,
    chase: bool,
    automation: Vec<(u32, engine::AutomationCurve)>,
    failed: Arc<AtomicBool>,
    budget: Duration,
    printing: bool,
}
impl Insert {
    fn prepare(
        db: &Catalog,
        root: &Path,
        p: &Project,
        id: &str,
        d: &Device,
        failed: Arc<AtomicBool>,
        printing: bool,
    ) -> io::Result<Self> {
        let frames = if printing { 512 } else { N };
        let mode = if d.buffered && !printing {
            Mode::Buffered
        } else {
            Mode::Direct
        };
        let (host, mut initial, _) = open(db, root, p.sample_rate, d, frames, mode)?;
        let mut automation = vec![];
        let (_, info) = find(db, d.plugin.as_ref().unwrap()).unwrap();
        let map = p.tempo_map().map_err(io::Error::other)?;
        for lane in engine::device_lanes(p, &map, id) {
            let param = info
                .params
                .iter()
                .find(|x| x.id.to_string() == lane.key)
                .ok_or_else(|| io::Error::other("Missing automated parameter"))?;
            if !lane
                .anchors()
                .iter()
                .all(|(_, v)| (param.min..=param.max).contains(v))
            {
                return Err(io::Error::other("Automation outside parameter range"));
            }
            initial.retain(|e| e.id != param.id);
            automation.push((param.id, lane))
        }
        Ok(Self {
            notes: vec![],
            held: vec![],
            chase: true,
            host: Mutex::new(host),
            initial,
            events: Vec::with_capacity(MAX_EVENTS),
            automation,
            failed,
            printing,
            budget: if printing {
                TIMEOUT
            } else {
                Duration::from_secs_f64(N as f64 / p.sample_rate as f64)
            },
        })
    }
    fn schedule(&mut self, first: i64, n: usize) -> bool {
        self.events.clear();
        self.events.extend_from_slice(&self.initial);
        for (id, lane) in &self.automation {
            let mut add = |offset: usize, value: f64| {
                if self.events.len() >= MAX_EVENTS {
                    return false;
                }
                self.events.push(Parameter {
                    stage: 0,
                    frame: offset as u32,
                    id: *id,
                    value,
                });
                true
            };
            // Preserve exact anchor offsets, interpolate sustained ramps at the DSP quantum.
            for offset in (0..n).step_by(64) {
                let at = (first + offset as i64).max(0) as usize;
                if !add(offset, lane.value(at)) {
                    return false;
                }
            }
            let points = lane.anchors();
            for &(at, value) in &points[points.partition_point(|(t, _)| (*t as i64) < first)..] {
                let offset = (at as i64 - first) as usize;
                if offset >= n {
                    break;
                }
                if !offset.is_multiple_of(64) && !add(offset, value) {
                    return false;
                }
            }
        }
        if self.chase && first + n as i64 > 0 {
            self.chase = false;
            if first > 0 {
                for (voice, note) in self.held.iter().enumerate() {
                    if note.start < first as usize && note.end > first as usize {
                        if self.events.len() == MAX_EVENTS {
                            return false;
                        }
                        self.events.push(Parameter::note(
                            0,
                            note.key,
                            true,
                            note.velocity,
                            voice as u32,
                        ));
                    }
                }
            }
        }
        for &(at, mut event) in
            &self.notes[self.notes.partition_point(|(at, _)| (*at as i64) < first)..]
        {
            let offset = (at as i64 - first) as usize;
            if offset >= n {
                break;
            }
            if self.events.len() == MAX_EVENTS {
                return false;
            }
            event.frame = offset as u32;
            self.events.push(event)
        }
        self.events
            .sort_unstable_by_key(|e| (e.frame, e.id, e.as_note().is_some_and(|n| n.1)));
        true
    }
}
impl engine::ExternalInsert for Insert {
    fn notes(&mut self, notes: &[engine::PluginNote]) {
        self.held = notes.to_vec();
        for (voice, note) in notes.iter().enumerate() {
            self.notes.push((
                note.start,
                Parameter::note(0, note.key, true, note.velocity, voice as u32),
            ));
            self.notes.push((
                note.end,
                Parameter::note(0, note.key, false, note.release, voice as u32),
            ));
        }
        self.notes.sort_by_key(|(at, _)| *at)
    }
    fn process(&mut self, first: i64, samples: &mut [Stereo]) -> bool {
        let n = samples.len();
        let mut input = [0.; 1024];
        let mut output = [0.; 1024];
        // Dropping an event batch can strand a note. Latch the fault until
        // a fresh host is installed, instead of playing stale voices.
        if self.failed.load(Relaxed) || !self.schedule(first, n) {
            self.failed.store(true, Relaxed);
            samples.fill([0.; 2]);
            return !self.printing;
        }
        for (i, [l, r]) in samples.iter().copied().enumerate() {
            input[i] = l;
            input[i + n] = r
        }
        let outcome = self.host.get_mut().unwrap().process(
            &input[..2 * n],
            &self.events,
            &mut output[..2 * n],
            Instant::now() + self.budget,
        );
        match outcome {
            Ok(Status::Processed | Status::Priming) => self.initial.clear(),
            Ok(Status::Missed(_)) if !self.printing => {}
            _ => {
                self.failed.store(true, Relaxed);
                if self.printing {
                    return false;
                }
            }
        }
        for (i, pair) in samples.iter_mut().enumerate() {
            *pair = [output[i], output[i + n]]
        }
        true
    }
}
#[derive(Clone, Default)]
pub struct Warnings(Vec<(Arc<AtomicBool>, Arc<str>)>);
impl Warnings {
    pub fn message(&self) -> Option<Arc<str>> {
        self.0
            .iter()
            .find(|(flag, _)| flag.load(Relaxed))
            .map(|(_, msg)| msg.clone())
    }
}
pub fn graph(
    p: &Project,
    root: &Path,
    range: [i64; 2],
    cursor: Option<usize>,
) -> Result<(engine::Live, Warnings), String> {
    let mut warnings = Warnings::default();
    if !p.devices.values().any(|d| d.plugin.is_some() && !d.bypass) {
        return match cursor {
            Some(frame) => engine::Live::window_at(p, root, frame, range[1]),
            None => engine::Live::window(p, root, range),
        }
        .map(|g| (g, warnings))
        .map_err(|e| e.to_string());
    }
    let db = catalog().unwrap_or_default();
    let runs = sharing::Sharing::load().runs(p, &db);
    let mut skip = std::collections::BTreeSet::new();
    let live = engine::Live::hosted(
        p,
        root,
        if cursor.is_some() {
            [0, range[1]]
        } else {
            range
        },
        cursor,
        |id, d| {
            let r = d.plugin.as_ref()?;
            let failed = Arc::new(AtomicBool::new(false));
            if skip.contains(id) {
                return None;
            }
            // A missing stage must not disable its neighbours. Fall back to individual hosts.
            if let Some(ids) = runs.get(id)
                && let Ok(insert) = sharing::grouped(&db, root, p, ids, failed.clone(), &mut skip)
            {
                let names = ids
                    .iter()
                    .map(|s| p.devices[s].plugin.as_ref().unwrap().name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                warnings.0.push((
                    failed,
                    format!("Group stopped responding ({names}). Restart in Devices.").into(),
                ));
                return Some(Box::new(insert));
            }
            match Insert::prepare(&db, root, p, id, d, failed.clone(), false) {
                Ok(insert) => {
                    warnings.0.push((
                        failed.clone(),
                        format!("{} stopped responding. Restart in Devices.", r.name).into(),
                    ));
                    Some(Box::new(insert))
                }
                Err(e) => {
                    failed.store(true, Relaxed);
                    warnings
                        .0
                        .push((failed, format!("{} bypassed. {e}", r.name).into()));
                    None
                }
            }
        },
    )
    .map_err(|e| e.to_string())?;
    Ok((live, warnings))
}
pub fn home() -> PathBuf {
    let dir = |s| std::env::var_os(s).map(PathBuf::from);
    dir("ALUJO_HOME").unwrap_or_else(|| {
        let base = if cfg!(windows) {
            dir("LOCALAPPDATA")
        } else if cfg!(target_os = "macos") {
            dir("HOME").map(|d| d.join("Library/Application Support"))
        } else {
            dir("XDG_CONFIG_HOME").or_else(|| dir("HOME").map(|d| d.join(".config")))
        };
        base.unwrap_or_else(std::env::temp_dir).join("Alujo")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alujo_studio::store::Store;
    use serde_json::json;
    #[test]
    fn rejects_unsafe_state_keys() {
        for key in ["..", "", &"a".repeat(63), &"/".repeat(64)] {
            assert_eq!(
                state(Path::new("."), key).unwrap_err().to_string(),
                "Invalid plugin state key"
            )
        }
    }
    #[test]
    #[ignore = "requires pinned fixtures, ALUJO_TEST_HOST and private ALUJO_HOME"]
    fn plugin_project_recall() {
        let dir = PathBuf::from(std::env::var_os("ALUJO_HOME").unwrap());
        assert!(!dir.exists(), "use a fresh ALUJO_HOME");
        fs::create_dir_all(&dir).unwrap();
        let mut db = Catalog::new();
        let bad = dir.join("invalid.clap");
        fs::write(&bad, b"not a plugin").unwrap();
        assert!(scan(&bad, &mut db, false).unwrap().blocked.is_some());
        assert!(catalog().unwrap().values().all(|e| e.blocked.is_some()));
        let mut keys = vec![("ALUJO_TEST_CLAP", true)];
        if cfg!(windows) {
            keys.push(("ALUJO_TEST_VST3", false))
        }
        for (var, opaque) in keys {
            let root = dir.join(var);
            let src = PathBuf::from(std::env::var_os(var).unwrap());
            let file = dir.join(src.file_name().unwrap());
            fs::copy(src, &file).unwrap();
            let entry = scan(&file, &mut db, true).unwrap();
            let info = entry.effects.first().unwrap();
            let d = Device {
                kind: "plugin".into(),
                plugin: Some(PluginRef {
                    instrument: false,
                    bus: 0,
                    format: entry.format.clone(),
                    binary: entry.hash.clone(),
                    id: info.id.clone(),
                    name: info.name.clone(),
                    state: None,
                }),
                ..Default::default()
            };
            let mut s = Store::create(&root, Project::default()).unwrap();
            s.apply(json!([
 {"op":"track.create","id":"trk_test"},
 {"op":"device.insert","track":"trk_test","id":"dev_voice","value":{"kind":"synth"}},
 {"op":"content.create","id":"cnt_test"},
 {"op":"notes.add","id":"cnt_test","notes":[{"key":60,"at":0,"length":15360}]},
 {"op":"clip.create","id":"clp_test","value":{"track":"trk_test","content":"cnt_test","length":15360}}
 ]),false).unwrap();
            let render = |p: &Project, warn: bool| {
                let (mut g, w) = graph(p, &root, [0, p.end_tick()], None).unwrap();
                let mut out = [[0.; 2]; 1024];
                assert_eq!(g.pull(&mut out), 1024);
                assert_eq!(w.message().is_some(), warn, "{:?}", w.message());
                out
            };
            let dry = render(&s.project, false);
            assert!(dry.iter().flatten().any(|x| x.abs() > 0.0001));
            let mut d = checkpoint(&root, 48000, d).unwrap();
            s.apply(
                json!([{"op":"device.insert","track":"master","id":"dev_fx","value":d}]),
                false,
            )
            .unwrap();
            d.params.insert(info.params[0].id.to_string(), 0.25);
            let d = checkpoint(&root, 48000, d).unwrap();
            assert_eq!(d.plugin.as_ref().unwrap().state.is_some(), opaque);
            s.apply(json!([{"op":"device.update","id":"dev_fx","value":{"params":d.params,"plugin":d.plugin}}]),false).unwrap();
            drop(s);
            let mut s = Store::open(&root, true).unwrap();
            assert!(engine::render(&s.project, &root, false).is_err());
            let wet = render(&s.project, false);
            assert!(
                dry.iter()
                    .flatten()
                    .zip(wet.iter().flatten())
                    .all(|(x, y)| *y == *x * 0.25)
            );
            s.apply(json!([{"op":"history.undo"}]), false).unwrap();
            assert_eq!(render(&s.project, false), dry);
            s.apply(json!([{"op":"history.redo"}]), false).unwrap();
            assert_eq!(render(&s.project, false), wet);
            if let Some(key) = d.plugin.as_ref().unwrap().state.as_deref() {
                let path = root.join(format!("assets/{key}.plugin"));
                let bytes = fs::read(&path).unwrap();
                fs::write(&path, "corrupt").unwrap();
                assert_eq!(render(&s.project, true), dry);
                assert!(checkpoint(&root, 48000, d.clone()).is_err());
                fs::write(path, bytes).unwrap();
            }
            let mut pair = s.project.clone();
            pair.master.push("dev_extra".into());
            pair.devices.insert("dev_extra".into(), d.clone());
            let grouped = sharing::Sharing::default().runs(&pair, &db);
            assert_eq!(grouped.len(), 1);
            let stacked = render(&pair, false);
            assert!(
                wet.iter()
                    .flatten()
                    .zip(stacked.iter().flatten())
                    .all(|(x, y)| *y == *x * 0.25)
            );
            let printed = freeze_all(&root, &s.project).unwrap();
            let ops = freeze_ops(&s.project, &printed);
            assert_eq!(ops.len(), 1);
            s.apply(json!(ops), false).unwrap();
            assert_eq!(render(&s.project, false), wet);
            let settings = alujo_studio::export::Settings {
                verified: true,
                ..Default::default()
            };
            alujo_studio::export::export(&s, &settings, None).unwrap();
            let mut stale = printed.clone();
            stale.seed += 1;
            assert!(engine::render(&stale, &root, false).is_err());
            drop(s);
            fs::write(&file, b"changed binary").unwrap();
            assert!(alujo_studio::export::verify(&root.join("receipt.json")).is_ok());
            if let Some(key) = d.plugin.as_ref().unwrap().state.as_deref() {
                let path = root.join(format!("assets/{key}.plugin"));
                let bytes = fs::read(&path).unwrap();
                fs::write(&path, b"damaged but hidden by a valid freeze").unwrap();
                assert!(alujo_studio::export::verify(&root.join("receipt.json")).is_err());
                fs::write(path, bytes).unwrap();
            }
            let mut s = Store::open(&root, true).unwrap();
            assert_eq!(render(&s.project, false), wet);
            let key = &s.project.devices["dev_fx"].frozen.as_ref().unwrap().pcm;
            fs::write(root.join(format!("assets/{key}.freeze")), b"truncated").unwrap();
            assert!(engine::render(&s.project, &root, false).is_err());
            s.apply(json!([{"op":"history.undo"}]), false).unwrap();
            assert_eq!(render(&s.project, true), dry);
            assert_eq!(s.project.devices["dev_fx"], d);
            let relocated = dir.join(format!("relocated.{}", entry.format));
            fs::copy(std::env::var_os(var).unwrap(), &relocated).unwrap();
            scan(&relocated, &mut db, false).unwrap();
            assert_eq!(render(&s.project, false), wet);
        }
    }
}
