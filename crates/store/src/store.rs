//! A checksummed append-only journal. A newline terminates each committed record.
//! Snapshots are disposable caches. Replay always checks every transition.
use crate::{
    Error, Result,
    model::*,
    ops::{self, Change},
    rules::digest,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    // Rendering, preset import and checkpoint workers can publish the same
    // asset concurrently. Never truncate another worker's temporary file.
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let (tmp, mut file) = loop {
        let id = SERIAL.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("tmp-{}-{id}", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let publish = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if let Err(e) = publish {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Entry {
    pub revision: u64,
    pub author: String,
    pub base: u64,
    pub previous: String,
    pub hash: String,
    pub ops: Vec<Value>,
    pub changes: Vec<Change>,
    pub undo_of: Option<u64>,
    pub checksum: String,
}
impl Entry {
    fn seal(&self) -> String {
        let mut doc = json!(self);
        doc.as_object_mut().unwrap().remove("checksum");
        digest(doc)
    }
}
#[derive(Serialize, Deserialize)]
struct Snapshot {
    project: Project,
    revision: u64,
    checksum: String,
}
#[path = "store_hash.rs"]
mod store_hash;
pub use store_hash::OpenProject;

// Only the lock owner may publish a snapshot. The background worker writes
// a private sibling and holds no lock. A stale suspended writer can only drop it.
struct Staged(PathBuf);
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
pub struct Store {
    pub root: PathBuf,
    pub project: OpenProject,
    pub entries: Vec<Entry>,
    pub warnings: Vec<String>,
    lock: File,
    pending: Option<std::thread::JoinHandle<Result<Staged>>>,
    dirty: bool,
    suspended: bool,
    journal_len: u64,
    log: File,
}
fn verification(path: &str, msg: impl ToString) -> Error {
    Error::new("E_VERIFY", path, msg)
}
// Comments are deliberately outside the audio hash. Verify the pin data
// against sealed journal changes before accepting a disposable checkpoint.
fn pins_match(entries: &[Entry], project: &Project) -> bool {
    let mut doc = json!({});
    for entry in entries {
        for change in &entry.changes {
            if change.path.first().is_some_and(|key| key == "pins")
                && change.apply(&mut doc).is_err()
            {
                return false;
            }
        }
    }
    doc.get("pins").map_or_else(
        || project.pins.is_empty(),
        |pins| *pins == json!(project.pins),
    )
}
fn arrangement_changes(changes: &[Change]) -> bool {
    changes.iter().all(|c| {
        matches!(
            c.path.first().map(String::as_str),
            Some("tracks" | "clips" | "devices")
        )
    })
}

fn restore(project: &mut OpenProject, e: &Entry) -> Result<()> {
    let metadata_only = arrangement_changes(&e.changes);
    let mut doc = if metadata_only {
        json!(project.arrangement())
    } else {
        json!(project)
    };
    for change in &e.changes {
        change
            .apply(&mut doc)
            .map_err(|err| verification("ops.jsonl", err))?;
    }
    let p: Project = serde_json::from_value(doc)?;
    p.validate()?;
    let hash = if metadata_only {
        let hash = project.digest(&p)?;
        project.install_arrangement(p);
        hash
    } else {
        let (full, hash) = OpenProject::prepare(p)?;
        *project = full;
        hash
    };
    if hash != e.hash {
        return Err(verification(
            "ops.jsonl",
            format!("Project hash mismatch at revision {}", e.revision),
        ));
    }
    Ok(())
}
impl Store {
    pub fn create(root: &Path, p: Project) -> Result<Self> {
        p.validate()?;
        if root.exists() && fs::read_dir(root)?.next().is_some() {
            return Err(Error::new("E_IN_USE", "dir", "Choose an empty directory"));
        }
        fs::create_dir_all(root)?;
        let mut store = Self::locked(root, true)?;
        for folder in ["assets", "originals"] {
            fs::create_dir_all(root.join(folder))?;
        }
        atomic(
            &root.join(".gitattributes"),
            b"assets/** filter=lfs diff=lfs merge=lfs -text\nops.jsonl merge=alujo\n",
        )?;
        atomic(&root.join(".gitignore"), b".alujo.lock\n*.tmp-*\n")?;
        let changes = ops::initial_diff(&json!(Project::default()), &json!(p));
        let (project, hash) = OpenProject::prepare(p)?;
        store.append(
            Entry {
                revision: 0,
                base: 0,
                previous: String::new(),
                hash,
                author: "system".into(),
                ops: vec![json!({"op":"project.new","version":1})],
                changes,
                undo_of: None,
                checksum: String::new(),
            },
            |_| {},
        )?;
        store.project = project;
        store.after_commit();
        Ok(store)
    }

    fn locked(root: &Path, new: bool) -> Result<Self> {
        if !new && !root.join("ops.jsonl").is_file() {
            return Err(Error::new("E_UNKNOWN_ID", "dir", "No Alujo journal here"));
        }
        let mut lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".alujo.lock"))?;
        lock.try_lock()
            .map_err(|_| Error::new("E_BUSY", "dir", "Project has an active writer"))?;
        lock.set_len(0)?;
        writeln!(
            lock,
            "{} {}",
            std::process::id(),
            std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .unwrap_or_default()
        )?;
        let log = OpenOptions::new()
            .read(true)
            // FILE_APPEND_DATA alone cannot truncate a torn record on Windows.
            // The exclusive project lock and commit's seek enforce append order.
            .write(true)
            .create_new(new)
            .open(root.join("ops.jsonl"))?;
        Ok(Self {
            root: root.into(),
            lock,
            pending: None,
            dirty: false,
            suspended: false,
            journal_len: 0,
            log,
            project: OpenProject::default(),
            entries: vec![],
            warnings: vec![],
        })
    }
    pub fn open(root: &Path, replay: bool) -> Result<Self> {
        let mut s = Self::locked(root, false)?;
        let bytes = fs::read(root.join("ops.jsonl"))?;
        let end = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |v| v + 1);
        if end == 0 {
            return Err(verification("ops.jsonl", "Missing complete initial record"));
        }
        if end < bytes.len() {
            s.log.set_len(end as u64)?;
            s.log.sync_all()?;
            s.warnings
                .push(format!("Discarded {} uncommitted bytes", bytes.len() - end));
        }
        s.journal_len = end as u64;
        for line in bytes[..end - 1].split(|b| *b == b'\n') {
            let e: Entry =
                serde_json::from_slice(line).map_err(|x| verification("ops.jsonl", x))?;
            let previous = s.entries.last().map_or("", |r| r.checksum.as_str());
            if e.revision != s.entries.len() as u64
                || e.checksum != e.seal()
                || e.previous != previous
            {
                return Err(verification(
                    "ops.jsonl",
                    format!("Broken log chain at {}", s.entries.len()),
                ));
            }
            s.entries.push(e);
        }
        let mut start = 0;
        if !replay {
            let snapshot = fs::read(root.join("project.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<Snapshot>(&b).ok());
            if let Some(snap) = snapshot
                && let Some(entry) = s.entries.get(snap.revision as usize)
                && entry.checksum == snap.checksum
                && let Ok((project, hash)) = OpenProject::prepare(snap.project)
                && hash == entry.hash
                && pins_match(&s.entries[..=snap.revision as usize], &project)
            {
                s.project = project;
                start = snap.revision as usize + 1;
            } else {
                s.warnings
                    .push("Missing or damaged snapshot. Rebuilt from journal.".into());
            }
        }
        if start != s.entries.len() {
            for e in &s.entries[start..] {
                restore(&mut s.project, e)?;
            }
            s.snapshot()?;
        }
        s.project.validate()?;
        Ok(s)
    }
    pub fn revision(&self) -> u64 {
        self.entries.last().map_or(0, |e| e.revision)
    }
    pub fn summary(&self) -> Value {
        json!({"revision":self.revision(),"project_hash":self.project.hash(),"warnings":self.warnings})
    }
    pub fn check_assets(&self) -> Result<()> {
        self.check_project_assets(&self.project)
    }
    pub fn check_project_assets(&self, project: &Project) -> Result<()> {
        // An audible later freeze can hide damaged earlier prints and state.
        // Verify the entire saved device library without loading any plugin.
        let mut seen = std::collections::BTreeSet::new();
        for d in project.devices.values().chain(project.presets.values()) {
            for (kind, key, limit) in [
                (
                    "plugin",
                    d.plugin.as_ref().and_then(|r| r.state.as_deref()),
                    1_048_576u64,
                ),
                (
                    "freeze",
                    d.frozen.as_ref().map(|f| f.pcm.as_str()),
                    1_000_000_000,
                ),
            ] {
                let Some(key) = key else { continue };
                if !seen.insert((kind, key)) {
                    continue;
                }
                if key.len() != 64 || !key.bytes().all(|v| v.is_ascii_hexdigit()) {
                    return Err(verification("assets", "Invalid device asset key"));
                }
                let path = self.root.join("assets").join(format!("{key}.{kind}"));
                if !path.is_file() || path.is_symlink() {
                    return Err(Error::new("E_ASSET_MISSING", "assets", key));
                }
                let file = File::open(path)?;
                let size = file.metadata()?.len();
                if size > limit || (kind == "freeze" && (size == 0 || size % 8 != 0)) {
                    return Err(verification(
                        "assets",
                        format!("Invalid {kind} asset size {key}"),
                    ));
                }
                let mut digest = blake3::Hasher::new();
                if std::io::copy(&mut file.take(limit + 1), &mut digest)? != size
                    || digest.finalize().to_hex().as_str() != key
                {
                    return Err(verification(
                        "assets",
                        format!("Damaged {kind} asset {key}"),
                    ));
                }
            }
        }
        for (id, asset) in &project.assets {
            let path = self.root.join("assets").join(format!("{id}.wav"));
            if !path.is_file() {
                return Err(Error::new("E_ASSET_MISSING", "assets", id));
            }
            let (rate, pcm) = crate::audio::read(&path)?;
            if pcm.len() != asset.frames
                || rate != asset.rate
                || alujo_dsp::pcm_hash(rate, &pcm).to_string() != *id
            {
                return Err(verification("assets", format!("Asset PCM mismatch {id}")));
            }
        }
        Ok(())
    }
    fn snapshot(&self) -> Result<()> {
        #[derive(Serialize)]
        struct BorrowedSnapshot<'a> {
            project: &'a Project,
            revision: u64,
            checksum: &'a str,
        }
        let snapshot = BorrowedSnapshot {
            project: &self.project,
            revision: self.revision(),
            checksum: &self.entries.last().unwrap().checksum,
        };
        atomic(
            &self.root.join("project.json"),
            &serde_json::to_vec(&snapshot)?,
        )
    }
    pub fn checkpoint(&mut self) -> Result<()> {
        self.active()?;
        self.discard_pending();
        if self.dirty {
            self.snapshot()?;
            self.dirty = false;
        }
        Ok(())
    }
    fn active(&self) -> Result<()> {
        if self.suspended {
            return Err(Error::new(
                "E_BUSY",
                "dir",
                "Resume the project before editing",
            ));
        }
        Ok(())
    }
    /// Keep the parsed session resident while another CLI may acquire the project.
    pub fn suspend(&mut self) -> Result<()> {
        if !self.suspended {
            self.lock.unlock()?;
            self.suspended = true;
        }
        Ok(())
    }
    // Cooperating writers only append. Check the length and terminal record
    // seal under the lock. A different tail requires full verified reopening.
    fn same_tail(&mut self) -> Result<bool> {
        let mut log = OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.root.join("ops.jsonl"))?;
        if log.metadata()?.len() != self.journal_len || self.journal_len < 67 {
            return Ok(false);
        }
        let mut tail = [0u8; 67];
        log.seek(SeekFrom::End(-67))?;
        log.read_exact(&mut tail)?;
        if &tail[..64] != self.entries.last().unwrap().checksum.as_bytes()
            || &tail[64..] != b"\"}\n"
        {
            return Ok(false);
        }
        self.log = log;
        Ok(true)
    }
    pub fn resume(&mut self) -> Result<()> {
        if self.suspended {
            self.lock
                .try_lock()
                .map_err(|_| Error::new("E_BUSY", "dir", "Project has an active writer"))?;
            match self.same_tail() {
                Ok(true) => self.suspended = false,
                other => {
                    self.lock.unlock()?;
                    other?;
                    let reopened = Self::open(&self.root, false)?;
                    self.dirty = false;
                    *self = reopened;
                }
            }
        }
        Ok(())
    }
    fn append(&mut self, mut entry: Entry, written: impl FnOnce(&Project)) -> Result<()> {
        self.active()?;
        entry.previous = self
            .entries
            .last()
            .map_or_else(String::new, |v| v.checksum.clone());
        entry.checksum = entry.seal();
        let mut bytes = serde_json::to_vec(&entry)?;
        bytes.push(b'\n');
        let old = self.log.seek(SeekFrom::End(0))?;
        if let Err(e) = self.log.write_all(&bytes).and_then(|_| {
            written(&self.project);
            self.log.sync_all()
        }) {
            self.log.set_len(old)?;
            self.log.sync_all()?;
            return Err(e.into());
        }
        self.journal_len = old + bytes.len() as u64;
        self.entries.push(entry);
        Ok(())
    }
    fn stage_snapshot(&mut self) -> Result<()> {
        let revision = self.revision();
        let checksum = self.entries.last().unwrap().checksum.clone();
        let notes = self.project.frozen_notes();
        let mut view = self.project.arrangement();
        view.contents.clear();
        let root = self.root.clone();
        let worker = move || -> Result<Staged> {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = root.join(format!("project.tmp-{}-{serial}", std::process::id()));
            let file = File::create_new(&path)?;
            let staged = Staged(path);
            let mut writer = std::io::BufWriter::new(file);
            // Keep the canonical note bytes shared even if an edit replaces
            // the entire content bank while this worker is still writing.
            let mut fields = json!(view);
            fields.as_object_mut().unwrap().remove("contents");
            write!(
                writer,
                "{{\"revision\":{revision},\"checksum\":\"{checksum}\",\"project\":{{\"contents\":"
            )?;
            writer.write_all(&notes)?;
            for (name, field) in fields.as_object().unwrap() {
                writer.write_all(b",")?;
                serde_json::to_writer(&mut writer, name)?;
                writer.write_all(b":")?;
                serde_json::to_writer(&mut writer, field)?;
            }
            writer.write_all(b"}}")?;
            writer.flush()?;
            writer.get_ref().sync_all()?;
            Ok(staged)
        };
        self.pending = Some(
            std::thread::Builder::new()
                .name("alujo-snapshot".into())
                .spawn(worker)?,
        );
        Ok(())
    }
    fn publish_ready(&mut self) -> Result<()> {
        if self.pending.as_ref().is_some_and(|t| t.is_finished()) {
            let staged = self
                .pending
                .take()
                .unwrap()
                .join()
                .map_err(|_| Error::new("E_IO", "snapshot", "Snapshot worker failed"))??;
            fs::rename(&staged.0, self.root.join("project.json"))?;
        }
        Ok(())
    }
    fn discard_pending(&mut self) {
        if let Some(job) = self.pending.take() {
            let _ = job.join();
        }
    }
    fn after_commit(&mut self) {
        self.dirty = true;
        let result = if self.revision() == 0 {
            self.checkpoint()
        } else {
            self.publish_ready().and_then(|()| {
                if self.pending.is_none() && self.revision().is_multiple_of(500) {
                    self.stage_snapshot()?;
                }
                Ok(())
            })
        };
        if let Err(e) = result {
            self.warnings
                .push(format!("Committed, snapshot pending: {e}"));
        }
    }
    /// Read a historical revision without publishing a checkpoint or moving the cursor.
    pub fn project_at(&self, revision: u64) -> Result<Project> {
        self.active()?;
        if revision > self.revision() {
            return Err(verification("revision", "Missing project revision"));
        }
        if revision == self.revision() {
            return Ok(self.project.clone());
        }
        let mut doc = json!(self.project);
        for e in self.entries[revision as usize + 1..].iter().rev() {
            for change in e.changes.iter().rev() {
                change.reverse().apply(&mut doc)?;
            }
        }
        let p: Project = serde_json::from_value(doc)?;
        p.validate()?;
        if p.hash() != self.entries[revision as usize].hash {
            return Err(verification("revision", "Project history mismatch"));
        }
        Ok(p)
    }
    /// Owner-only journal transition. These operations are never dispatched by apply.
    pub fn commit_version(&mut self, base: u64, p: Project, op: Value) -> Result<Value> {
        self.commit_as(base, p, op, "owner")
    }
    /// Install an already validated version or reviewed production result.
    pub fn commit_as(&mut self, base: u64, p: Project, op: Value, author: &str) -> Result<Value> {
        self.active()?;
        if base != self.revision() {
            return Err(Error::new(
                "E_CONFLICT",
                "base",
                "The project changed. Refresh versions.",
            ));
        }
        p.validate()?;
        let changes = ops::diff(&json!(self.project), &json!(p));
        self.finish(
            p,
            Entry {
                revision: base + 1,
                base,
                author: author.into(),
                ops: vec![op],
                changes,
                undo_of: None,
                previous: String::new(),
                checksum: String::new(),
                hash: String::new(),
            },
            |_| true,
            false,
            None,
        )
    }
    // Navigation has a physical predecessor in the journal and a logical
    // predecessor on the active branch. Only the latter is part of its undo stack.
    fn lineage(&self, after: u64) -> impl Iterator<Item = &Entry> {
        let mut cursor = self.revision();
        std::iter::from_fn(move || {
            while cursor > after {
                let e = &self.entries[cursor as usize];
                let op = e.ops.first().unwrap_or(&Value::Null);
                cursor -= 1;
                match op["op"].as_str() {
                    Some("branch.adopt") => cursor = 0,
                    Some("branch.switch") => {
                        cursor = op["parent"].as_u64().unwrap_or(0).min(cursor)
                    }
                    Some("branch.create" | "branch.discard" | "mixer.save" | "mixer.delete") => (),
                    _ => return Some(e),
                }
            }
            None
        })
    }
    fn history(&self, op: &Value, author: &str) -> Result<(u64, Vec<Change>)> {
        let redo = op["op"] == "history.redo";
        let mut undone = std::collections::BTreeSet::new();
        for e in self.lineage(0) {
            if undone.contains(&e.revision) {
                continue;
            }
            let is_undo = e.ops.first().is_some_and(|o| o["op"] == "history.undo");
            if let Some(target) = e.undo_of {
                undone.insert(target);
            }
            if is_undo != redo
                || op["batch"].as_u64().is_some_and(|n| n != e.revision)
                || (op["by_author"] == true && author != e.author)
            {
                continue;
            }
            return Ok((
                e.revision,
                e.changes.iter().rev().map(Change::reverse).collect(),
            ));
        }
        Err(Error::new(
            "E_UNKNOWN_ID",
            "history",
            "No matching history entry",
        ))
    }
    pub fn apply(&mut self, batch: Value, dry: bool) -> Result<Value> {
        self.apply_if(batch, |_| !dry, None)
    }

    /// Audition a validated batch after its complete record is written. Only
    /// a successful return commits it. On error the caller must restore audio
    /// from the unchanged project if the callback ran.
    pub fn apply_with_preview(
        &mut self,
        batch: Value,
        mut preview: impl FnMut(Project),
    ) -> Result<Value> {
        self.apply_if(batch, |_| true, Some(&mut preview))
    }

    /// Evaluate the exact validated diff once before writing or auditioning.
    /// Rejection returns a dry-run receipt for the caller's approval workflow.
    /// A preview has the same rollback contract as in `apply_with_preview`.
    pub fn apply_if(
        &mut self,
        batch: Value,
        allow: impl FnOnce(&Value) -> bool,
        preview: Option<&mut dyn FnMut(Project)>,
    ) -> Result<Value> {
        self.active()?;
        if let Some(fields) = batch.as_object() {
            for k in fields.keys() {
                if !matches!(k.as_str(), "author" | "base" | "ops") {
                    return Err(ops::bad(k, "Unknown batch field"));
                }
            }
            if fields.get("author").is_some_and(|x| !x.is_string()) {
                return Err(ops::bad("author", "Expected a name"));
            }
        }
        let rev = self.revision();
        let base = match batch.get("base") {
            Some(n) => n
                .as_u64()
                .ok_or_else(|| Error::new("E_SCHEMA", "base", "Expected revision number"))?,
            None => rev,
        };
        if base > rev {
            return Err(Error::new("E_CONFLICT", "base", "Future revision"));
        }
        let mut ops: Vec<Value> =
            serde_json::from_value(batch.get("ops").unwrap_or(&batch).clone())?;
        let author = batch
            .get("author")
            .and_then(Value::as_str)
            .unwrap_or("local")
            .to_string();
        if self.entries[base as usize + 1..].iter().any(|e| {
            matches!(
                e.ops.first().and_then(|o| o["op"].as_str()),
                Some("branch.switch" | "branch.adopt")
            )
        }) {
            return Err(Error::new(
                "E_CONFLICT",
                "base",
                "The active branch changed. Refresh before editing.",
            ));
        }
        let mut undo_of = None;
        let mut since = base;
        let history = if ops.len() == 1
            && matches!(ops[0]["op"].as_str(), Some("history.undo" | "history.redo"))
        {
            ops::envelope(&ops[0])?;
            let (id, changes) = self.history(&ops[0], &author)?;
            ops[0]["batch"] = json!(id);
            ops[0]["version"] = json!(1);
            undo_of = Some(id);
            since = id;
            Some(changes)
        } else {
            None
        };
        // Metadata-only batches use the same dispatcher, validators and diff
        // format. Every content ID remains visible but its notes are untouched.
        let metadata_only = if let Some(changes) = &history {
            arrangement_changes(changes)
        } else {
            base == rev
                && ops.iter().all(|o| {
                    matches!(
                        o["op"].as_str(),
                        Some(
                            "track.update"
                                | "track.move"
                                | "track.route"
                                | "clip.update"
                                | "clip.move"
                                | "clip.resize"
                                | "device.update"
                                | "param.set"
                        )
                    )
                })
        };
        let view = metadata_only.then(|| self.project.arrangement());
        let current = view.as_ref().unwrap_or(&self.project);
        if base == rev && history.is_none() {
            let (p, changes) = ops::edit_with_diff(current, &mut ops, rev + 1)?;
            return self.finish(
                p,
                Entry {
                    author,
                    revision: rev + 1,
                    base,
                    ops,
                    changes,
                    undo_of: None,
                    hash: String::new(),
                    previous: String::new(),
                    checksum: String::new(),
                },
                allow,
                metadata_only,
                preview,
            );
        }
        let before = json!(current);
        let mut source = before.clone();
        let changes = if let Some(changes) = history {
            changes
        } else {
            for e in self.entries[base as usize + 1..].iter().rev() {
                for c in e.changes.iter().rev() {
                    c.reverse().apply(&mut source)?;
                }
            }
            let p = ops::edit(&serde_json::from_value(source.clone())?, &mut ops, rev + 1)?;
            ops::diff(&source, &json!(p))
        };
        // Canceled edit/undo pairs have no remaining write footprint. Keep an
        // undo of a pre-base edit visible and check its inverse normally.
        let mut canceled = std::collections::BTreeSet::new();
        let later: Vec<_> = self.lineage(since).collect();
        for e in &later {
            if !canceled.contains(&e.revision)
                && let Some(id) = e.undo_of
                && id > since
            {
                canceled.insert(id);
                canceled.insert(e.revision);
            }
        }
        let mut conflicts = vec![];
        for e in later
            .iter()
            .rev()
            .filter(|e| !canceled.contains(&e.revision))
        {
            for c in &e.changes {
                if changes.iter().any(|k| k.overlaps(c))
                    || (undo_of.is_none() && ops.iter().any(|o| ops::reads(o, &c.path, &source)))
                {
                    conflicts.push(format!(
                        "{} by {} at {}",
                        c.path.join("."),
                        e.author,
                        e.revision
                    ));
                }
            }
        }
        if !conflicts.is_empty() {
            return Err(Error::new("E_CONFLICT", "base", conflicts.join(", ")));
        }
        let mut doc = before;
        for c in &changes {
            c.apply(&mut doc)?;
        }
        let p: Project = serde_json::from_value(doc)?;
        p.validate().map_err(|e| {
            if base != rev || undo_of.is_some() {
                Error::new("E_CONFLICT", &e.path, e.to_string())
            } else {
                e
            }
        })?;
        self.finish(
            p,
            Entry {
                author,
                revision: rev + 1,
                base,
                ops,
                changes,
                undo_of,
                hash: String::new(),
                previous: String::new(),
                checksum: String::new(),
            },
            allow,
            metadata_only,
            preview,
        )
    }

    /// Restore a labelled revision as a new, undoable journal entry. Retain
    /// all current version labels so the user can switch back to a newer take.
    /// Never truncate the journal, replace its genesis, or delete asset files.
    pub fn restore_version(&mut self, name: &str, author: &str, base: u64) -> Result<Value> {
        self.active()?;
        if base != self.revision() {
            return Err(Error::new(
                "E_CONFLICT",
                "base",
                "The song changed. Review history before restoring.",
            ));
        }
        let target = *self
            .project
            .versions
            .get(name)
            .filter(|&&r| r <= base)
            .ok_or_else(|| Error::new("E_UNKNOWN_ID", "versions", name))?;
        let before = json!(self.project);
        let mut doc = before.clone();
        for entry in self.entries[target as usize + 1..].iter().rev() {
            for change in entry.changes.iter().rev() {
                change.reverse().apply(&mut doc)?;
            }
        }
        doc["versions"] = before["versions"].clone();
        let changes = ops::diff(&before, &doc);
        let p: Project = serde_json::from_value(doc)?;
        p.validate()?;
        self.finish(
            p,
            Entry {
                author: author.into(),
                revision: base + 1,
                base,
                ops: vec![json!({"op":"version.restore","version":1,"name":name,"target":target})],
                changes,
                undo_of: None,
                hash: String::new(),
                previous: String::new(),
                checksum: String::new(),
            },
            |_| true,
            false,
            None,
        )
    }

    pub fn imported(&mut self, p: Project, report: Value) -> Result<Value> {
        self.commit_media(p, report, false)
    }
    pub fn recorded(&mut self, p: Project, report: Value) -> Result<Value> {
        self.commit_media(p, report, true)
    }
    fn commit_media(&mut self, p: Project, report: Value, recorded: bool) -> Result<Value> {
        self.active()?;
        let (author, op) = if recorded {
            ("desktop", "record.commit")
        } else {
            ("import", "asset.import")
        };
        p.validate()?;
        let changes = ops::diff(&json!(self.project), &json!(p));
        self.finish(
            p,
            Entry {
                author: author.into(),
                revision: self.revision() + 1,
                base: self.revision(),
                ops: vec![json!({"op":op,"version":1,"report":report})],
                changes,
                undo_of: None,
                hash: String::new(),
                previous: String::new(),
                checksum: String::new(),
            },
            |_| true,
            false,
            None,
        )
    }
    fn finish(
        &mut self,
        mut p: Project,
        mut e: Entry,
        allow: impl FnOnce(&Value) -> bool,
        metadata_only: bool,
        preview: Option<&mut dyn FnMut(Project)>,
    ) -> Result<Value> {
        let end = p.end_tick().max(self.project.end_tick());
        let staged = if metadata_only {
            e.hash = self.project.digest(&p)?;
            None
        } else {
            let (full, hash) = OpenProject::prepare(std::mem::take(&mut p))?;
            e.hash = hash;
            Some(full)
        };
        let diff = serde_json::to_value(&e.changes)?;
        let dry = !allow(&diff);
        let mut out = json!({"revision":if dry{self.revision()}else{e.revision},"project_hash":e.hash,
            "dry_run":dry,"rebased":e.base!=self.revision(),"ops":e.ops,
            "affected_ticks":[0,end]});
        out["diff"] = diff;
        if !dry {
            self.append(e, |previous| {
                if let Some(send) = preview {
                    // Metadata edits borrow the existing content bank. Audio
                    // needs a complete immutable copy, including every note.
                    let project = match &staged {
                        Some(full) => (**full).clone(),
                        None => Project {
                            contents: previous.contents.clone(),
                            ..p.clone()
                        },
                    };
                    send(project);
                }
            })?;
            if let Some(full) = staged {
                self.project = full;
            } else {
                self.project.install_arrangement(p);
            }
            self.after_commit();
        }
        out["warnings"] = json!(self.warnings);
        Ok(out)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.discard_pending();
        if self.dirty {
            if self.suspended {
                if self.lock.try_lock().is_err() || !self.same_tail().unwrap_or(false) {
                    return;
                }
                self.suspended = false;
            }
            let _ = self.checkpoint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verify_hidden_assets_and_concurrent_immutable_writes() {
        let dir = std::env::temp_dir().join(format!("alujo-asset-review-{}", std::process::id()));
        let mut s = Store::create(&dir, Project::default()).unwrap();
        let bytes = [7u8; 4096];
        let key = blake3::hash(&bytes).to_hex().to_string();
        let path = dir.join(format!("assets/{key}.freeze"));
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| atomic(&path, &bytes).unwrap());
            }
        });
        s.project.presets.insert(
            "saved".into(),
            Device {
                kind: "utility".into(),
                frozen: Some(Freeze {
                    key: "b".repeat(64),
                    pcm: key,
                }),
                ..Default::default()
            },
        );
        s.check_assets().unwrap();
        fs::write(&path, [0; 4096]).unwrap();
        assert!(s.check_assets().is_err());
        drop(s);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn approval_precedes_audition_and_uses_the_committed_diff() {
        let dir = std::env::temp_dir().join(format!("alujo-gate-{}", std::process::id()));
        let mut s = Store::create(&dir, crate::song::generate(98, 2, 1, 48000).unwrap()).unwrap();
        let batch = json!([{"op":"track.update","id":"trk_00","value":{"gain_db":-4.}}]);
        let journal = dir.join("ops.jsonl");
        let before = fs::read(&journal).unwrap();
        let denied = s
            .apply_if(
                batch.clone(),
                |_| false,
                Some(&mut |_| panic!("unapproved audio")),
            )
            .unwrap();
        assert_eq!(denied["dry_run"], true);
        assert_eq!(s.revision(), 0);
        assert_eq!(fs::read(&journal).unwrap(), before);
        let mut played = Vec::new();
        let receipt = s
            .apply_if(
                batch,
                |diff| *diff == denied["diff"],
                Some(&mut |p| played.push(p.hash())),
            )
            .unwrap();
        assert_eq!(receipt["diff"], denied["diff"]);
        assert_eq!(receipt["project_hash"], denied["project_hash"]);
        assert_eq!(played, [s.project.hash()]);
        drop(s);
        assert_eq!(Store::open(&dir, true).unwrap().project.hash(), played[0]);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn preview_matches_committed_audio_and_skips_invalid_batches() {
        let dir = std::env::temp_dir().join(format!("alujo-preview-{}", std::process::id()));
        {
            let mut s =
                Store::create(&dir, crate::song::generate(98, 2, 1, 48000).unwrap()).unwrap();
            assert!(
                s.apply_with_preview(json!({"base":9, "ops":[]}), |_| panic!(
                    "previewed conflict"
                ))
                .is_err()
            );
            let id = s.project.contents.keys().next().unwrap().clone();
            for batch in [
                json!([{"op":"track.update","id":"trk_00","value":{"gain_db":-4.}}]),
                json!([{"op":"notes.add","id":id,"notes":[{"key":60,"at":0,"length":100}]}]),
            ] {
                let mut hashes = Vec::new();
                s.apply_with_preview(batch, |p| hashes.push(p.hash()))
                    .unwrap();
                assert_eq!(hashes, [s.project.hash()]);
            }
        }
        assert_eq!(Store::open(&dir, false).unwrap().revision(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn staged_snapshot_preserves_contents_and_revision() {
        let dir = std::env::temp_dir().join(format!("alujo-stage-{}", std::process::id()));
        {
            let mut s =
                Store::create(&dir, crate::song::generate(98, 2, 1, 48000).unwrap()).unwrap();
            s.apply(
                json!([{"op":"track.update","id":"trk_00","value":{"gain_db":-4.}}]),
                false,
            )
            .unwrap();
            let hash = s.project.hash();
            s.stage_snapshot().unwrap();
            s.apply(
                json!([{"op":"track.update","id":"trk_00","value":{"gain_db":-5.}}]),
                false,
            )
            .unwrap();
            while s.pending.as_ref().is_some_and(|t| !t.is_finished()) {
                std::thread::yield_now();
            }
            s.publish_ready().unwrap();
            let snap: Snapshot =
                serde_json::from_slice(&fs::read(dir.join("project.json")).unwrap()).unwrap();
            assert_eq!(snap.project.hash(), hash);
            assert_eq!(snap.checksum, s.entries[1].checksum);
            assert_eq!(snap.revision, 1);
            assert_ne!(snap.project.hash(), s.project.hash());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
