//! Desktop engine and read-only project replica. Engine and clients share
//! the journal's change format, validation, rebase and undo implementation.
//! All transport and project reconstruction runs outside the UI thread.
use alujo_cli::access;
use alujo_studio::{
    Error, Result,
    model::Project,
    ops::Change,
    store::{Entry, Store},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
mod client;
#[allow(unsafe_code)]
mod levels;
mod versions;
mod wire;
/// A separate owner connection keeps slow version queries off the UI thread.
pub fn version_request(root: &Path, params: Value) -> Result<Value> {
    Session::open(root)?.call("versions", params)
}
/// Per-task assistant connection. The project token is never installed in
/// the process environment or put in a provider request.
pub struct AssistantEndpoint {
    session: Session,
    token: String,
}
impl AssistantEndpoint {
    pub fn open(root: &Path, token: String) -> Result<Self> {
        Ok(Self {
            session: Session::open(root)?,
            token,
        })
    }
}
impl alujo_cli::mcp::Endpoint for AssistantEndpoint {
    fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        self.session.call(
            "agent.mcp",
            json!({"token":self.token,"name":name,"args":args}),
        )
    }
}
pub fn approve_proposal(root: &Path, id: &str) -> Result<Value> {
    Session::open(root)?.call("review.approve", json!({"id":id}))
}
pub use client::Client;
use wire::Session;
fn error(msg: &str) -> Error {
    Error::new("E_PROTOCOL", "engine", msg)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct History {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub revision: u64,
    pub author: String,
    pub title: String,
}
impl From<&Entry> for History {
    fn from(e: &Entry) -> Self {
        let first = e.ops.first().unwrap_or(&Value::Null);
        let mut title = first["op"].as_str().unwrap_or("edit").replace('.', " ");
        if let Some(name) = first["name"].as_str().or_else(|| first["id"].as_str()) {
            title.push_str(&format!(" · {name}"));
        }
        if e.ops.len() > 1 {
            title.push_str(&format!(" + {}", e.ops.len() - 1))
        }
        Self {
            branch: match first["op"].as_str() {
                Some("branch.switch" | "branch.adopt") => first["name"].as_str().map(str::to_owned),
                _ => None,
            },
            revision: e.revision,
            author: e.author.clone(),
            title,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Delta {
    history: History,
    changes: Vec<Change>,
    hash: Option<String>,
}

fn dispatch(
    store: &mut Store,
    live: &mut crate::live::Live,
    levels: Option<&mut levels::Publisher>,
    grace: &mut u64,
    method: &str,
    mut params: Value,
) -> Result<Value> {
    match method {
        "subscribe" => Ok(json!({
         "project":store.project,"revision":store.revision(),
         "hash":store.entries.last().unwrap().hash,
         "history":store.entries.iter().map(History::from).collect::<Vec<_>>(),
         "warnings":store.warnings,"pid":std::process::id(),"meters":levels.map(|p|&p.id),
        })),
        "sync" => {
            let revision = params["revision"]
                .as_u64()
                .filter(|n| *n <= store.revision())
                .ok_or_else(|| error("Invalid cursor"))?;
            let deltas = store.entries[revision as usize + 1..]
                .iter()
                .take(128)
                .map(|e| Delta {
                    history: History::from(e),
                    changes: e.changes.clone(),
                    hash: e.revision.is_multiple_of(100).then(|| e.hash.clone()),
                })
                .collect::<Vec<_>>();
            let mut status = live.status();
            if params["meter_ring"] == 2 && levels.is_some() && store.project.tracks.len() < 4096 {
                status["meters"] = Value::Null;
            }
            Ok(json!({"batches":deltas,"head":store.revision(),"status":status}))
        }
        "apply" => store.apply(params, false),
        "review.approve" => access::approve(
            store,
            params["id"]
                .as_str()
                .ok_or_else(|| error("Missing proposal"))?,
        ),
        "agent.mcp" => {
            let args = params["args"].take();
            let name = params["name"]
                .as_str()
                .ok_or_else(|| error("Tool name required"))?;
            access::tool(
                store,
                params["token"].as_str().unwrap_or_default(),
                name,
                args,
            )
        }
        "record.commit" => crate::recording::sessions::commit(
            store,
            params["id"]
                .as_str()
                .ok_or_else(|| error("Missing take ID"))?,
            serde_json::from_value(params["placement"].clone())?,
            params["base"]
                .as_u64()
                .ok_or_else(|| error("Missing revision"))?,
        ),
        "import" => {
            let path = Path::new(
                params["path"]
                    .as_str()
                    .ok_or_else(|| error("Expected a path"))?,
            );
            let mut p = store.project.clone();
            let report = alujo_studio::formats::import(&store.root, &mut p, path)?;
            store.imported(p, report)
        }
        "restore" => store.restore_version(
            params["name"]
                .as_str()
                .ok_or_else(|| error("Version name required"))?,
            "desktop",
            params["base"]
                .as_u64()
                .ok_or_else(|| error("Base revision required"))?,
        ),
        "transport" if params["op"] == "disconnect_grace" => {
            *grace = params["seconds"]
                .as_u64()
                .filter(|s| *s <= 60)
                .ok_or_else(|| error("Expected 0 to 60 seconds"))?;
            Ok(Value::Null)
        }
        "transport" => {
            live.command(params.take());
            Ok(Value::Null)
        }
        "checkpoint" => {
            store.checkpoint()?;
            Ok(store.summary())
        }
        "summary" => Ok(store.summary()),
        "history" => {
            let first = params["after"].as_u64().map_or(0, |r| r.saturating_add(1));
            let author = params["author"].as_str();
            let limit = params["limit"].as_u64().unwrap_or(100).clamp(1, 1000) as usize;
            let entries = store
                .entries
                .iter()
                .skip(first.min(store.entries.len() as u64) as usize)
                .filter(|e| author.is_none_or(|a| a == e.author))
                .take(limit)
                .map(History::from)
                .collect::<Vec<_>>();
            Ok(json!({"history":entries,"head":store.revision()}))
        }
        _ => Err(error("Unknown engine method")),
    }
}

/// Own the journal exclusively until the last peer disconnects. An unclean
/// disconnect is tolerated for a brief grace period for UI reconnection.
pub fn serve(root: &Path) -> Result<()> {
    let mut store = Store::open(root, false)?;
    let listener = wire::listen(root)?;
    let mut levels = levels::Publisher::create(root);
    let mut live = crate::live::Live::new();
    let mut versions = versions::SessionState::default();
    live.update(Arc::new(store.project.clone()), root);
    let (tx, rx) = mpsc::sync_channel::<wire::Request>(64);
    let peers = Arc::new(());
    let count = Arc::downgrade(&peers);
    thread::spawn(move || wire::accept(listener, tx, peers));
    let mut grace = 2;
    let mut ever_connected = false;
    let mut active = Instant::now();
    let mut installed = store.revision();
    let mut last_update = Instant::now();
    let mut received = last_update;
    let mut dispatched = last_update;
    let mut next_frame = Instant::now();
    let interval = Duration::from_secs_f64(1.0 / 60.0);
    loop {
        if Instant::now() >= next_frame {
            if let Some(ring) = levels.as_mut() {
                let status = live.status();
                ring.publish(
                    &store.project,
                    store.revision(),
                    status["tick"].as_u64().unwrap_or(0),
                    &status["meters"],
                );
            }
            next_frame += interval;
            if next_frame <= Instant::now() {
                next_frame = Instant::now() + interval;
            }
        }
        let request = match rx.recv_timeout(next_frame.saturating_duration_since(Instant::now())) {
            Ok(r) => Some(r),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if count.strong_count() > 1 || request.is_some() {
            ever_connected = true;
            active = Instant::now();
        } else if active.elapsed() > Duration::from_secs(if ever_connected { grace } else { 15 }) {
            break;
        }
        if installed != store.revision()
            && (last_update.elapsed() >= Duration::from_millis(16)
                || request.as_ref().is_none_or(|r| r.method == "transport"))
        {
            live.update_received(Arc::new(store.project.clone()), root, received, dispatched);
            installed = store.revision();
            last_update = Instant::now();
        }
        if let Some(r) = request {
            let started = Instant::now();
            let before = store.revision();
            let bridge = r.method == "agent.bridge";
            let mut params = r.params;
            let name = if bridge {
                params["name"].as_str().unwrap_or_default().to_owned()
            } else {
                r.method
            };
            let args = if bridge {
                params["args"].take()
            } else {
                params.take()
            };
            let token = params["token"].as_str().unwrap_or_default();
            let result = if !bridge && name == "versions" {
                versions.dispatch(&mut store, &mut live, args)
            } else if name == "apply" && last_update.elapsed() >= interval && live.is_playing() {
                // Overlap playback with the journal flush. This server still
                // serialises all requests and replies only after sync succeeds.
                let mut previewed = false;
                let mut audition = |p| {
                    live.update_received(Arc::new(p), root, r.received, started);
                    previewed = true;
                };
                let result = if bridge {
                    access::live_apply(&mut store, token, args, &mut audition)
                } else {
                    store.apply_with_preview(args, audition)
                };
                if previewed {
                    if result.is_err() {
                        live.update(Arc::new(store.project.clone()), root);
                    }
                    installed = store.revision();
                    last_update = Instant::now();
                }
                result
            } else if bridge && matches!(name.as_str(), "apply" | "preview") {
                access::tool(&mut store, token, &name, args)
            } else if bridge {
                access::bridge(&mut store, token, &name, &args, |store| {
                    dispatch(
                        store,
                        &mut live,
                        levels.as_mut(),
                        &mut grace,
                        &name,
                        args.clone(),
                    )
                })
            } else {
                dispatch(
                    &mut store,
                    &mut live,
                    levels.as_mut(),
                    &mut grace,
                    &name,
                    args,
                )
            };
            if before != store.revision() {
                versions.invalidate(&mut live);
                received = r.received;
                dispatched = started;
            }
            let _ = r.reply.send(result);
            // The first edit after idle must not wait for the next meter tick.
            // During bursts publish the latest revision at most once per period.
            if installed != store.revision() && last_update.elapsed() >= interval {
                live.update_received(Arc::new(store.project.clone()), root, received, dispatched);
                installed = store.revision();
                last_update = Instant::now();
            }
        }
    }
    store.checkpoint()
}

/// Newline-delimited automation bridge to an already running desktop engine.
/// Accept a batch, an array of operations, or {"method":"subscribe"}.
/// A rejection is a response, not a reason to stop reading later batches.
pub fn agent(root: &Path) -> Result<()> {
    let mut session = Session::open(root)?;
    let mut stdout = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let result = (|| -> Result<Value> {
            let mut batch: Value = serde_json::from_str(&line)?;
            let name = batch["method"].as_str().unwrap_or("apply").to_owned();
            let args = if batch.get("method").is_some() {
                batch
                    .get_mut("params")
                    .map(Value::take)
                    .unwrap_or(json!({}))
            } else if batch.is_array() {
                json!({"ops":batch})
            } else {
                batch
            };
            session
                .call(
                    "agent.bridge",
                    json!({"token":access::token(),"name":name,"args":args}),
                )
                .map(alujo_cli::mcp::data_envelope)
        })();
        let reply = match result {
            Ok(v) => json!({"result":v}),
            Err(e) => json!({"error":alujo_cli::mcp::data_envelope(json!(e))}),
        };
        writeln!(stdout, "{}", reply)?;
        stdout.flush()?;
    }
    Ok(())
}
impl alujo_cli::mcp::Endpoint for Session {
    fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        self.call(
            "agent.mcp",
            json!({"token":access::token(),"name":name,"args":args}),
        )
    }
}

/// The MCP surface stays restricted to the shared tool catalogue. Wire
/// methods such as file import and transport are never model-callable.
pub fn mcp(root: &Path) -> Result<()> {
    alujo_cli::mcp::run_with(
        Session::open(root)?,
        std::io::stdin().lock(),
        std::io::stdout().lock(),
    )
}
