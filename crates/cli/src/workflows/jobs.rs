//! Short-lived handles in the journal owner. Jobs only compute on snapshots.
//! Publishing a result never writes audio, advances a head or approves edits.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)] // Control-plane job expiry only.
use super::*;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

struct Job {
    grant: String,
    tool: String,
    head: String,
    base: u64,
    progress: Arc<AtomicU8>,
    result: Option<Result<Value>>,
    started: Instant,
    submitted: bool,
}
static JOBS: Mutex<BTreeMap<String, Job>> = Mutex::new(BTreeMap::new());
type Work = Box<dyn FnOnce() -> Result<Value> + std::marker::Send>;
fn task(s: &Store, name: &str, args: &Value) -> Result<Work> {
    let root = s.root.clone();
    match name {
        "compare" => {
            exact(args, &["base", "kind", "name", "choices"])?;
            if args.get("choices").is_some() && args["kind"] != "merge" {
                return Err(bad("Choices require a merge comparison"));
            }
            let (a, b) = versions::pair(s, args)?;
            Ok(Box::new(move || {
                Ok(versions::compare(&root, &a, &b)?.report)
            }))
        }
        "deconstruct" => {
            exact(args, &["base", "asset", "rights"])?;
            let id = args["asset"]
                .as_str()
                .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| bad("Expected a registered asset hash"))?
                .to_owned();
            let asset = s
                .project
                .assets
                .get(&id)
                .ok_or_else(|| bad("Unknown project asset"))?
                .clone();
            let rights = args["rights"]
                .as_str()
                .ok_or_else(|| bad("Confirm rights before analysis"))?
                .to_owned();
            if asset.frames > asset.rate as usize * 600 {
                return Err(bad("Analyze up to ten minutes at a time"));
            }
            Ok(Box::new(move || {
                production::analyze(&root, &id, &asset, &rights)
            }))
        }
        "compose" | "generate" => {
            exact(
                args,
                &["base", "bars", "seed", "role", "at", "tonic", "prompt"],
            )?;
            let recipe = production::recipe(s, name, args)?;
            Ok(Box::new(move || production::produce(&root, recipe)))
        }
        _ => Err(bad("Unknown production workflow")),
    }
}
fn start(s: &Store, grant: &str, name: &str, args: &Value) -> Result<Route> {
    current(s, args)?;
    let work = task(s, name, args)?;
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| bad("Job ID unavailable"))?;
    let id = blake3::hash(&bytes).to_string()[..32].to_owned();
    let progress = Arc::new(AtomicU8::new(0));
    let mut jobs = JOBS.lock().unwrap();
    jobs.retain(|_, j| j.result.is_none() || j.started.elapsed() < Duration::from_secs(900));
    if jobs.len() >= 128
        || jobs.values().filter(|j| j.result.is_none()).count() >= 2
        || jobs
            .values()
            .any(|j| j.grant == grant && j.result.is_none())
    {
        return Err(Error::new(
            "E_BUSY",
            "job",
            "Wait for the active job or cached results to expire",
        ));
    }
    let key = id.clone();
    let flag = progress.clone();
    thread::Builder::new()
        .name("alujo-mcp-work".into())
        .spawn(move || {
            let answer = if flag
                .compare_exchange(0, 10, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| {
                    Err(Error::new("E_WORKER", "job", "Production worker stopped"))
                })
            } else {
                Ok(Value::Null)
            };
            if let Some(job) = JOBS.lock().unwrap().get_mut(&key) {
                job.result = Some(if flag.load(Ordering::Acquire) == 255 {
                    Ok(Value::Null)
                } else {
                    answer
                });
            }
        })?;
    jobs.insert(
        id.clone(),
        Job {
            grant: grant.into(),
            tool: name.into(),
            head: s.entries.last().unwrap().checksum.clone(),
            base: s.revision(),
            progress,
            result: None,
            started: Instant::now(),
            submitted: false,
        },
    );
    Ok(Route::Reply(
        json!({"status":"queued","job":id,"revision":s.revision(),"committed":false}),
    ))
}
pub(super) fn handle(
    s: &Store,
    grant: &str,
    name: &str,
    action: &str,
    args: Value,
) -> Result<Route> {
    if action == "start" {
        return start(s, grant, name, &args);
    }
    if action == "submit" {
        exact(&args, &["job", "base"])?;
        current(s, &args)?;
    } else {
        exact(&args, &["job"])?;
    }
    let id = args["job"]
        .as_str()
        .ok_or_else(|| bad("Expected a job ID"))?;
    let mut jobs = JOBS.lock().unwrap();
    let job = jobs
        .get_mut(id)
        .filter(|j| {
            j.grant == grant && j.tool == name && j.started.elapsed() < Duration::from_secs(900)
        })
        .ok_or_else(|| Error::new("E_UNKNOWN_ID", "job", "Job unavailable or expired"))?;
    if action == "cancel" && job.result.is_none() {
        job.progress.store(255, Ordering::Release)
    }
    let percent = job.progress.load(Ordering::Acquire);
    let mut reply =
        json!({"job":id,"revision":job.base,"committed":false,"submitted":job.submitted});
    let status = match &job.result {
        _ if percent == 255 => "cancelled",
        None if percent == 0 => "queued",
        None => "running",
        Some(Err(e)) => {
            reply["error"] = json!(e);
            "failed"
        }
        Some(Ok(_)) => "complete",
    };
    reply["status"] = json!(status);
    if action == "submit" {
        if job.submitted || s.entries.last().unwrap().checksum != job.head {
            return Err(Error::new(
                "E_CONFLICT",
                "job",
                "Job submitted or project changed",
            ));
        }
        if status != "complete" {
            return Err(bad("Only a completed draft can be submitted"));
        }
        let Some(Ok(result)) = &job.result else {
            unreachable!()
        };
        let recipe = result["recipe"].clone();
        job.submitted = true;
        return Ok(Route::Review(recipe));
    }
    if action == "result"
        && status == "complete"
        && let Some(Ok(result)) = &job.result
    {
        reply["result"] = result.clone();
    }
    Ok(Route::Reply(reply))
}
