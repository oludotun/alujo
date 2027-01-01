use super::*;
use crossbeam_queue::ArrayQueue;
use std::{
    collections::VecDeque,
    process::{Command, Stdio},
};

/// A subscription applies only contiguous batches and never publishes a
/// partially applied revision. Throw away the whole mirror on any error.
struct Mirror {
    doc: Value,
    revision: u64,
}
impl Mirror {
    fn apply(&mut self, batch: Delta) -> Result<History> {
        if batch.history.revision != self.revision + 1 {
            return Err(error("Missing batch"));
        }
        for change in batch.changes {
            change.apply(&mut self.doc)?
        }
        if let Some(hash) = batch.hash {
            self.check(&hash)?
        }
        self.revision = batch.history.revision;
        Ok(batch.history)
    }
    fn project(&self) -> Result<Arc<Project>> {
        Ok(Arc::new(Project::deserialize(&self.doc)?))
    }
    fn check(&self, hash: &str) -> Result<()> {
        if self.project()?.hash() != hash {
            return Err(error("Project drift detected. Reloading."));
        }
        Ok(())
    }
}

enum Event {
    Snapshot {
        project: Arc<Project>,
        revision: u64,
        history: Vec<History>,
        warnings: Vec<String>,
        pid: u32,
    },
    Committed {
        project: Arc<Project>,
        revision: u64,
        history: Vec<History>,
    },
    Receipt {
        error: Option<Error>,
        ops: Vec<Value>,
    },
    Offline(String),
}
struct Work {
    method: &'static str,
    params: Value,
}
struct Peer<'a> {
    session: Session,
    mirror: Mirror,
    ring: Option<levels::Ring>,
    status: Value,
    synced: Instant,
    events: &'a mpsc::Sender<Event>,
    meters: &'a ArrayQueue<Value>,
}

impl<'a> Peer<'a> {
    fn open(
        root: &Path,
        events: &'a mpsc::Sender<Event>,
        meters: &'a ArrayQueue<Value>,
    ) -> Result<Self> {
        let mut session = Session::open(root)?;
        let mut doc = session.call("subscribe", json!({}))?;
        let mirror = Mirror {
            doc: doc["project"].take(),
            revision: serde_json::from_value(doc["revision"].take())?,
        };
        mirror.check(doc["hash"].as_str().unwrap_or(""))?;
        let event = Event::Snapshot {
            project: mirror.project()?,
            revision: mirror.revision,
            history: serde_json::from_value(doc["history"].take())?,
            warnings: serde_json::from_value(doc["warnings"].take())?,
            pid: serde_json::from_value(doc["pid"].take())?,
        };
        let _ = events.send(event);
        Ok(Self {
            session,
            mirror,
            ring: doc["meters"]
                .as_str()
                .and_then(|id| levels::Ring::open(root, id)),
            status: Value::Null,
            synced: Instant::now(),
            events,
            meters,
        })
    }

    fn pull(&mut self) -> Result<()> {
        loop {
            let mut update = self.session.call(
                "sync",
                json!({"revision":self.mirror.revision,"meter_ring":if self.ring.is_some(){2}else{0}}),
            )?;
            let changes: Vec<Delta> = serde_json::from_value(update["batches"].take())?;
            if !changes.is_empty() {
                let history = changes
                    .into_iter()
                    .map(|d| self.mirror.apply(d))
                    .collect::<Result<Vec<_>>>()?;
                let _ = self.events.send(Event::Committed {
                    project: self.mirror.project()?,
                    revision: self.mirror.revision,
                    history,
                });
            }
            if update["head"] == self.mirror.revision {
                // Keep only the freshest status during OS modal dialogs,
                // without dropping any committed project changes.
                self.status = update["status"].take();
                self.synced = Instant::now();
                self.read_levels();
                return Ok(());
            }
        }
    }

    fn read_levels(&mut self) {
        if let Some(ring) = &self.ring
            && self.status["playing"] == true
        {
            ring.latest(self.mirror.revision, &self.mirror.doc, &mut self.status);
        }
        self.meters.force_push(self.status.clone());
    }
    fn run(&mut self, rx: &mpsc::Receiver<Work>) -> Result<()> {
        self.pull()?;
        loop {
            match rx.recv_timeout(Duration::from_millis(16)) {
                Ok(work) => {
                    let report = work.method != "transport";
                    let mut params = work.params;
                    // Preserve the captured base for conflict detection. A disconnected
                    // request may already be in the journal. Never replay it blindly.
                    let result = self.session.call(work.method, params.clone());
                    if let Err(e) = &result
                        && e.code == "E_PROTOCOL"
                    {
                        if report {
                            let _ = self.events.send(Event::Receipt {
                                error: Some(error(
                                    "Acknowledgement lost. Verify the last edit in History.",
                                )),
                                ops: vec![],
                            });
                        }
                        return Err(error(&e.to_string()));
                    }
                    if report {
                        let ops = if result.is_err() {
                            serde_json::from_value(params["ops"].take()).unwrap_or_default()
                        } else {
                            vec![]
                        };
                        // Pull first so a visible acknowledgement implies UI state >= the receipt.
                        let pulled = self.pull();
                        let _ = self.events.send(Event::Receipt {
                            error: result.err(),
                            ops,
                        });
                        pulled?;
                    } else {
                        self.pull()?
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.ring.is_none() || self.synced.elapsed() >= Duration::from_millis(80) {
                        self.pull()?
                    } else {
                        self.read_levels()
                    }
                }
            }
        }
    }
}

struct Child {
    process: std::process::Child,
    log: thread::JoinHandle<String>,
}
fn start(root: &Path, exe: &Path) -> std::io::Result<Child> {
    use std::io::Read;
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut process = cmd
        .env_remove(alujo_cli::access::TOKEN_ENV)
        .arg("--engine")
        .arg(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stderr = process.stderr.take().expect("piped engine diagnostics");
    // An invalid journal should expose the engine's verification error, not
    // just "pipe not found". Never block the engine on driver log output.
    let log = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.by_ref().take(4096).read_to_end(&mut bytes);
        let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        String::from_utf8_lossy(&bytes).trim().to_string()
    });
    Ok(Child { process, log })
}

fn worker(
    root: PathBuf,
    exe: PathBuf,
    rx: mpsc::Receiver<Work>,
    events: mpsc::Sender<Event>,
    meters: Arc<ArrayQueue<Value>>,
) {
    let mut child: Option<Child> = None;
    let mut launch_failure = None;
    let mut next_spawn = Instant::now();
    let mut last_failure = String::new();
    loop {
        if let Some(status) = child
            .as_mut()
            .and_then(|p| p.process.try_wait().ok().flatten())
        {
            let log = child.take().unwrap().log.join().unwrap_or_default();
            if !status.success() {
                launch_failure = Some(if log.is_empty() {
                    format!("Engine stopped ({status})")
                } else {
                    log
                });
            }
        }
        let cause = match Peer::open(&root, &events, &meters) {
            Ok(mut peer) => {
                last_failure.clear();
                launch_failure = None;
                match peer.run(&rx) {
                    Ok(()) => break,
                    Err(e) => e.to_string(),
                }
            }
            Err(e) => launch_failure.clone().unwrap_or_else(|| e.to_string()),
        };
        if cause != last_failure {
            if events.send(Event::Offline(cause.clone())).is_err() {
                break;
            }
            last_failure = cause;
        }
        if child.is_none() && Instant::now() >= next_spawn {
            match start(&root, &exe) {
                Ok(process) => child = Some(process),
                Err(e) => {
                    launch_failure = Some(e.to_string());
                }
            }
            next_spawn = Instant::now() + Duration::from_secs(2);
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(work) if work.method != "transport" => {
                let _ = events.send(Event::Receipt {
                    error: Some(error("Engine disconnected. Edit was not sent.")),
                    ops: vec![],
                });
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => (),
        }
    }
    if let Some(mut process) = child {
        // A second UI or agent may be using the engine. Reap, never kill.
        thread::spawn(move || {
            let _ = process.process.wait();
        });
    }
}

pub struct Client {
    pub branch: String,
    pub project: Arc<Project>,
    pub revision: u64,
    pub status: Value,
    pub connected: bool,
    pub history: Vec<History>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub conflict: Option<String>,
    pub pending: usize,
    pub pid: u32,
    pub offline: Option<String>,
    events: mpsc::Receiver<Event>,
    meters: Arc<ArrayQueue<Value>>,
    work: mpsc::SyncSender<Work>,
    conflicts: VecDeque<(String, u64, Vec<Value>)>,
}
impl Client {
    pub fn new(root: &Path) -> Self {
        Self::with_executable(root, &std::env::current_exe().expect("executable path"))
    }
    pub fn with_executable(root: &Path, exe: &Path) -> Self {
        let (work, requests) = mpsc::sync_channel(128);
        let (updates, events) = mpsc::channel();
        let root = root.to_owned();
        let exe = exe.to_owned();
        let meters = Arc::new(ArrayQueue::new(1));
        let latest = meters.clone();
        thread::spawn(move || worker(root, exe, requests, updates, latest));
        Self {
            work,
            events,
            meters,
            project: Arc::new(Project::default()),
            revision: 0,
            branch: "main".into(),
            history: vec![],
            warnings: vec![],
            pid: 0,
            status: Value::Null,
            pending: 0,
            connected: false,
            error: None,
            conflict: None,
            offline: None,
            conflicts: VecDeque::new(),
        }
    }
    pub fn poll(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Snapshot {
                    project,
                    revision,
                    history,
                    warnings,
                    pid,
                } => {
                    self.project = project;
                    self.revision = revision;
                    self.branch = history
                        .iter()
                        .rev()
                        .find_map(|e| e.branch.clone())
                        .unwrap_or_else(|| "main".into());
                    self.history = history;
                    self.warnings = warnings;
                    if self.pid != 0 && self.pid != pid {
                        self.warnings.push("Engine restarted. Recovered the last committed revision from the journal.".into())
                    }
                    self.pid = pid;
                    self.connected = true;
                    self.offline = None;
                }
                Event::Committed {
                    project,
                    revision,
                    history,
                } => {
                    self.project = project;
                    self.revision = revision;
                    if let Some(n) = history.iter().rev().find_map(|e| e.branch.clone()) {
                        self.branch = n;
                    }
                    self.history.extend(history);
                }
                Event::Offline(e) => {
                    self.connected = false;
                    self.offline = Some(e);
                    self.status = Value::Null;
                }
                Event::Receipt { error, ops } => {
                    self.pending = self.pending.saturating_sub(1);
                    if let Some(e) = error {
                        if e.code == "E_CONFLICT" && !ops.is_empty() {
                            self.conflicts
                                .push_back((e.to_string(), self.revision, ops));
                            self.conflict = self.conflicts.front().map(|(msg, ..)| msg.clone());
                        } else {
                            self.error = Some(e.to_string())
                        }
                    }
                }
            }
        }
        if let Some(latest) = self.meters.pop()
            && self.connected
        {
            self.status = latest;
        }
    }
    fn send(&mut self, method: &'static str, params: Value) -> bool {
        if !self.connected {
            self.error = Some("Wait for the project to reconnect before editing.".into());
            return false;
        }
        if self.work.try_send(Work { method, params }).is_err() {
            self.error = Some("The engine request queue is full or unavailable. Try again.".into());
            return false;
        }
        if method != "transport" {
            self.pending += 1
        }
        true
    }
    pub fn approve(&mut self, id: &str) {
        self.send("review.approve", json!({"id":id}));
    }
    pub fn edit_at(&mut self, base: u64, ops: Vec<Value>) {
        self.send("apply", json!({"author":"desktop","base":base,"ops":ops}));
    }
    pub fn edit(&mut self, ops: Vec<Value>) {
        self.edit_at(self.revision, ops)
    }
    pub fn resolve(&mut self, keep_mine: bool) {
        if let Some((_, base, ops)) = self.conflicts.front() {
            if keep_mine && !self.send("apply", json!({"author":"desktop","base":base,"ops":ops})) {
                return;
            }
            self.conflicts.pop_front();
            self.conflict = self.conflicts.front().map(|(msg, ..)| msg.clone());
        }
    }
    pub fn command(&mut self, cmd: Value) {
        self.send("transport", cmd);
    }
    pub fn version(&mut self, name: &str) {
        self.edit(vec![json!({"op":"version.name","name":name})])
    }
    pub fn restore(&mut self, name: &str) {
        self.send("restore", json!({"name":name,"base":self.revision}));
    }
    pub fn checkpoint(&mut self) {
        self.send("checkpoint", json!({}));
    }
    pub fn commit_take(&mut self, id: &str, placement: &crate::recording::sessions::Placement) {
        self.send(
            "record.commit",
            json!({"id":id,"placement":placement,"base":self.revision}),
        );
    }
    pub fn import(&mut self, path: &Path) {
        if let Some(path) = path.to_str() {
            self.send("import", json!({"path":path}));
        } else {
            self.error = Some("The file path cannot be encoded as UTF-8.".into());
        }
    }
}

#[cfg(test)]
#[path = "replica_tests.rs"]
mod replica_tests;
