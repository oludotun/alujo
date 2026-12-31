//! A single bounded FIFO. Only the supervisor thread creates workers and
//! touches the cache. The UI only submits, reads status and changes flags.
use crate::{Request, cache, manifest, process};
use alujo_model::{Error, Result};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum State {
    Queued,
    Running { percent: u8 },
    Paused { percent: u8 },
    Saving,
    Complete { output: String, reused: bool },
    Failed { code: String, message: String },
    Cancelled,
}

impl State {
    pub fn finished(&self) -> bool {
        matches!(
            self,
            Self::Complete { .. } | Self::Failed { .. } | Self::Cancelled
        )
    }
}

#[derive(Clone)]
pub struct Ticket {
    key: String,
    state: Arc<Mutex<State>>,
}

impl Ticket {
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    /// Cancel wins until the supervisor claims the atomic publication step.
    /// Returning true guarantees this job will not publish a cache receipt.
    pub fn cancel(&self) -> bool {
        let mut current = self.state.lock().unwrap();
        if current.finished() || *current == State::Saving {
            return false;
        }
        *current = State::Cancelled;
        true
    }

    fn update(&self, next: State) -> bool {
        let mut current = self.state.lock().unwrap();
        if current.finished() {
            return false;
        }
        *current = next;
        true
    }
}

#[derive(Default)]
struct Control {
    paused: AtomicBool,
    stopped: AtomicBool,
}

impl Control {
    fn step(&self, ticket: &Ticket, percent: u8) -> bool {
        while self.paused.load(Relaxed) && !self.stopped.load(Relaxed) {
            if !ticket.update(State::Paused { percent }) {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
        !self.stopped.load(Relaxed) && ticket.update(State::Running { percent })
    }

    fn execute(&self, root: &Path, job: &Request, ticket: &Ticket) -> Result<State> {
        if !self.step(ticket, 0) {
            return Ok(State::Cancelled);
        }
        if let Some(output) = cache::lookup(root, job)? {
            return Ok(State::Complete {
                output,
                reused: true,
            });
        }
        let cancelled = || self.stopped.load(Relaxed) || ticket.state() == State::Cancelled;
        if cancelled() {
            return Ok(State::Cancelled);
        }
        let data = process::run(job, cancelled, |percent| self.step(ticket, percent))?;
        if !self.step(ticket, 100) || !ticket.update(State::Saving) {
            return Ok(State::Cancelled);
        }
        let output = cache::publish(root, job, &data)?;
        Ok(State::Complete {
            output,
            reused: false,
        })
    }
}

pub struct Queue {
    send: Option<mpsc::SyncSender<(Request, Ticket)>>,
    control: Arc<Control>,
    supervisor: Option<thread::JoinHandle<()>>,
}

impl Queue {
    pub fn new(root: PathBuf) -> Result<Self> {
        let (send, jobs) = mpsc::sync_channel::<(Request, Ticket)>(16);
        let control = Arc::new(Control::default());
        let flags = control.clone();
        let supervisor = thread::Builder::new()
            .name("model-queue".into())
            .spawn(move || {
                for (job, ticket) in jobs {
                    let state = match flags.execute(&root, &job, &ticket) {
                        Ok(result) => result,
                        Err(_) if flags.stopped.load(Relaxed) => State::Cancelled,
                        Err(e) => State::Failed {
                            code: e.code,
                            message: e.message,
                        },
                    };
                    ticket.update(state);
                }
            })?;
        Ok(Self {
            send: Some(send),
            control,
            supervisor: Some(supervisor),
        })
    }

    pub fn submit(&self, job: Request, accepted_manifest: &str) -> Result<Ticket> {
        if accepted_manifest != manifest().id() {
            return Err(Error::new(
                "E_LICENCE",
                "worker",
                "Review and accept the current test worker terms",
            ));
        }
        job.validate()?;
        let ticket = Ticket {
            key: job.key(),
            state: Arc::new(Mutex::new(State::Queued)),
        };
        self.send
            .as_ref()
            .unwrap()
            .try_send((job, ticket.clone()))
            .map_err(|_| Error::new("E_BUSY", "worker", "Queue full or unavailable"))?;
        Ok(ticket)
    }

    pub fn pause(&self, pause: bool) {
        self.control.paused.store(pause, Relaxed);
    }

    pub fn paused(&self) -> bool {
        self.control.paused.load(Relaxed)
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.control.stopped.store(true, Relaxed);
        self.send.take();
        if let Some(worker) = self.supervisor.take() {
            let _ = worker.join();
        }
    }
}
