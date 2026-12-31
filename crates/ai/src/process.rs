//! One short-lived worker per cache miss, using private inherited pipes.
//! No executable, filename or command is supplied by a project.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]
use crate::{Request, hash, manifest};
use alujo_model::{Error, Result};
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

pub const WORKER_FLAG: &str = "--alujo-worker";
const LIMIT: usize = 4096;
const POLL: Duration = Duration::from_millis(10);
const TIMEOUT: Duration = Duration::from_secs(5);

fn fault(message: &str) -> Error {
    Error::new("E_WORKER", "worker", message)
}

fn read(input: &mut impl Read) -> Result<Value> {
    let mut len = [0u8; 4];
    input.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    if !(1..=LIMIT).contains(&n) {
        return Err(fault("Invalid worker frame size"));
    }
    let mut data = vec![0; n];
    input.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}

fn send(out: &mut impl Write, message: Value) -> Result<()> {
    let data = serde_json::to_vec(&message)?;
    if data.len() > LIMIT {
        return Err(fault("Oversized worker frame"));
    }
    out.write_all(&(data.len() as u32).to_le_bytes())?;
    out.write_all(&data)?;
    out.flush()?;
    Ok(())
}

/// Child entry point. Each progress request advances one bounded test step.
/// With no next request the child sleeps on its pipe, including during pause.
pub fn serve() -> Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut job: Option<Request> = None;
    let mut progress = 0;
    for id in 1..=104 {
        let msg = read(&mut input)?;
        if msg["jsonrpc"] != "2.0" || msg["id"] != id {
            return Err(fault("Invalid request sequence"));
        }
        let method = msg["method"].as_str().unwrap_or_default();
        let result = match method {
            "initialize" if id == 1 && msg["params"]["version"] == 1 => {
                json!({"version":1,"manifest":manifest()})
            }
            "submit" if id == 2 && msg["params"]["model"] == manifest().id() => {
                let req: Request = serde_json::from_value(msg["params"]["job"].clone())?;
                req.validate()?;
                let key = req.key();
                job = Some(req);
                json!({"key":key})
            }
            "progress" if job.is_some() && progress < 100 => {
                thread::sleep(Duration::from_millis(40));
                progress += 5;
                json!({"percent":progress})
            }
            "cancel" if job.is_some() => json!({"cancelled":true}),
            "result" if progress == 100 => {
                let data = job.as_ref().unwrap().output();
                json!({"output":hash(&data), "data":data})
            }
            _ => return Err(fault("Unexpected worker method")),
        };
        send(
            &mut output,
            json!({"jsonrpc":"2.0", "id":id, "result":result}),
        )?;
        if matches!(method, "cancel" | "result") {
            return Ok(());
        }
    }
    Err(fault("Too many requests"))
}

struct Session {
    child: Child,
    replies: mpsc::Receiver<Result<Value>>,
    reader: Option<thread::JoinHandle<()>>,
    id: u32,
}

impl Drop for Session {
    fn drop(&mut self) {
        // Only ever terminate the child owned by this session. Closing the
        // receiver first also releases a reader blocked by unsolicited frames.
        let (_, empty) = mpsc::channel();
        self.replies = empty;
        self.child.stdin.take();
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Session {
    fn start() -> Result<Self> {
        let mut cmd = Command::new(std::env::current_exe()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000 | 0x00004000); // no window, below normal
        }
        let mut child = cmd
            .arg(WORKER_FLAG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut pipe = child.stdout.take().unwrap();
        let (tx, replies) = mpsc::sync_channel(1);
        let mut session = Self {
            child,
            replies,
            reader: None,
            id: 0,
        };
        session.reader = Some(thread::Builder::new().name("worker-replies".into()).spawn(
            move || {
                loop {
                    let frame = read(&mut pipe);
                    let failed = frame.is_err();
                    if tx.send(frame).is_err() || failed {
                        break;
                    }
                }
            },
        )?);
        Ok(session)
    }

    fn request(
        &mut self,
        method: &str,
        params: Value,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Value> {
        self.id += 1;
        send(
            self.child.stdin.as_mut().unwrap(),
            json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}),
        )?;
        let start = Instant::now();
        loop {
            match self.replies.recv_timeout(POLL) {
                Ok(reply) => {
                    let msg = reply.map_err(|_| fault("Worker exited or sent an invalid frame"))?;
                    if msg["jsonrpc"] != "2.0" || msg["id"] != self.id {
                        return Err(fault("Invalid worker response sequence"));
                    }
                    if let Some(error) = msg.get("error") {
                        return Err(if error["code"] == -32001 {
                            Error::new("E_MEMORY", "worker", "Worker ran out of memory")
                        } else {
                            fault("Worker rejected the request")
                        });
                    }
                    return msg
                        .get("result")
                        .cloned()
                        .ok_or_else(|| fault("Missing worker result"));
                }
                Err(RecvTimeoutError::Disconnected) => return Err(fault("Worker disconnected")),
                Err(RecvTimeoutError::Timeout) => {
                    if cancelled() {
                        return Err(fault("Job cancelled"));
                    }
                    if start.elapsed() >= TIMEOUT {
                        return Err(fault("Worker timed out"));
                    }
                }
            }
        }
    }
}

pub fn run(
    job: &Request,
    cancelled: impl Fn() -> bool,
    step: impl Fn(u8) -> bool,
) -> Result<Vec<u8>> {
    let mut session = Session::start()?;
    let hello = session.request("initialize", json!({"version":1}), &cancelled)?;
    if hello != json!({"version":1,"manifest":manifest()}) {
        return Err(fault("Unexpected worker manifest"));
    }
    let accepted = session.request(
        "submit",
        json!({"model": manifest().id(), "job":job}),
        &cancelled,
    )?;
    if accepted["key"] != job.key() {
        return Err(fault("Worker accepted a different job"));
    }
    let mut percent = 0;
    loop {
        if !step(percent) {
            let _ = session.request("cancel", json!({}), &|| true);
            return Err(fault("Job cancelled"));
        }
        if percent == 100 {
            break;
        }
        let next = session.request("progress", json!({}), &cancelled)?["percent"]
            .as_u64()
            .filter(|&n| n > u64::from(percent) && n <= 100)
            .ok_or_else(|| fault("Invalid worker progress"))?;
        percent = next as u8;
    }
    let result = session.request("result", json!({}), &cancelled)?;
    let data: Vec<u8> = serde_json::from_value(result["data"].clone())?;
    if data != job.output() || result["output"] != hash(&data) {
        return Err(fault("Invalid worker output"));
    }
    session.child.stdin.take();
    let start = Instant::now();
    while start.elapsed() < TIMEOUT && !cancelled() {
        if let Some(status) = session.child.try_wait()? {
            return if status.success() {
                Ok(data)
            } else {
                Err(fault("Worker failed after result"))
            };
        }
        thread::sleep(POLL);
    }
    Err(fault("Missing clean worker shutdown"))
}
