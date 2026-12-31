//! One-period device adapter. The audio side only exchanges preallocated
//! packets. A separate worker owns every OS wait and the helper process.
use crate::{Host, MAX_EVENTS, Mode, Parameter, Status, invalid};
use crossbeam_queue::ArrayQueue;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::*},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const SLOTS: usize = 3;
struct Packet {
    id: u64,
    source: Vec<f32>,
    result: Vec<f32>,
    events: Vec<Parameter>,
    state: Status,
}
struct Queues {
    free: ArrayQueue<Packet>,
    work: ArrayQueue<Packet>,
    done: ArrayQueue<Packet>,
    stopped: AtomicBool,
}

/// Retain this on a control thread. Dropping it stops and joins the worker.
pub struct Control {
    queues: Arc<Queues>,
    worker: Option<JoinHandle<()>>,
    pid: u32,
}

/// Single-owner callback endpoint. Recreate the pair on transport reset,
/// device format change or restart to discard all previously queued audio.
pub struct Port {
    worker: thread::Thread,
    queues: Arc<Queues>,
    last: Vec<f32>,
    returned: Vec<Parameter>,
    frames: usize,
    stages: usize,
    period: u64,
    misses: u8,
    status: Status,
}

impl Control {
    pub fn pid(&self) -> u32 {
        self.pid
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        self.queues.stopped.store(true, Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

// Only the worker computes a wall-time deadline.
#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
pub(crate) fn attach(mut host: Host) -> io::Result<(Control, Port)> {
    if host.mode != Mode::Direct || host.status() != Status::Ready {
        return Err(invalid("attach a newly started direct host"));
    }
    let pid = host.pid().ok_or_else(|| invalid("no child"))?;
    let plan = &host.plan;
    let (frames, channels, stages) = (plan.frames, plan.channels, plan.chain.len());
    let budget = Duration::from_secs_f64(frames as f64 / plan.rate as f64);
    let q = Arc::new(Queues {
        free: ArrayQueue::new(SLOTS),
        work: ArrayQueue::new(SLOTS),
        done: ArrayQueue::new(SLOTS),
        stopped: AtomicBool::new(false),
    });
    for _ in 0..SLOTS {
        let packet = Packet {
            id: 0,
            source: vec![0.; plan.samples()],
            result: vec![0.; plan.samples()],
            events: Vec::with_capacity(MAX_EVENTS),
            state: Status::Ready,
        };
        assert!(q.free.push(packet).is_ok());
    }
    let run = q.clone();
    let worker = thread::Builder::new()
        .name("alujo-plugin-worker".into())
        .spawn(move || {
            while !run.stopped.load(Acquire) {
                let Some(mut p) = run.work.pop() else {
                    thread::park();
                    continue;
                };
                p.state = host
                    .process(
                        &p.source,
                        &p.events,
                        &mut p.result,
                        std::time::Instant::now() + budget,
                    )
                    .unwrap_or(Status::InvalidReply);
                p.events.clear();
                p.events.extend_from_slice(host.parameters());
                // Exactly SLOTS packets exist in total across all three queues.
                if run.done.push(p).is_err() {
                    break;
                }
            }
        })?;
    let port = Port {
        worker: worker.thread().clone(),
        queues: q.clone(),
        last: vec![0.; channels],
        returned: Vec::with_capacity(MAX_EVENTS),
        frames,
        stages,
        period: 0,
        misses: 0,
        status: Status::Ready,
    };
    Ok((
        Control {
            queues: q,
            worker: Some(worker),
            pid,
        },
        port,
    ))
}

impl Port {
    pub fn latency_frames(&self) -> usize {
        self.frames
    }
    pub fn parameters(&self) -> &[Parameter] {
        &self.returned
    }
    /// Consume only the preceding period, then submit this one. No locks,
    /// joins, waits, IPC calls, heap growth or clock reads on this path.
    pub fn cycle(&mut self, input: &[f32], events: &[Parameter], out: &mut [f32]) -> Status {
        out.fill(0.);
        self.returned.clear();
        if matches!(
            self.status,
            Status::Crashed | Status::InvalidReply | Status::Suspended
        ) {
            return self.status;
        }
        if self.queues.stopped.load(Acquire) {
            self.status = Status::Suspended;
            return self.status;
        }
        if input.len() != self.frames * self.last.len()
            || out.len() != input.len()
            || input.iter().any(|x| !x.is_finite())
            || !crate::valid_events(events, self.frames, self.stages)
        {
            self.status = Status::InvalidReply;
            return self.status;
        }
        let mut status = if self.period == 0 {
            Status::Priming
        } else {
            Status::Missed(0)
        };
        for _ in 0..SLOTS {
            let Some(p) = self.queues.done.pop() else {
                break;
            };
            if p.id == self.period {
                status = p.state;
                if status == Status::Processed {
                    out.copy_from_slice(&p.result);
                    self.returned.extend_from_slice(&p.events);
                }
            } else if matches!(
                p.state,
                Status::Crashed | Status::InvalidReply | Status::Suspended
            ) {
                status = p.state;
            }
            // The packet came out of done, so free has space.
            let _ = self.queues.free.push(p);
        }
        match status {
            Status::Processed => {
                self.misses = 0;
                for (prev, channel) in self.last.iter_mut().zip(out.chunks_exact(self.frames)) {
                    *prev = channel[self.frames - 1];
                }
            }
            Status::Priming => (),
            _ => {
                if matches!(status, Status::Missed(_)) {
                    self.misses += 1;
                    status = if self.misses >= 8 {
                        Status::Suspended
                    } else {
                        Status::Missed(self.misses)
                    };
                }
                crate::fade(&mut self.last, out, self.frames);
            }
        }
        self.status = status;
        if matches!(
            status,
            Status::Processed | Status::Priming | Status::Missed(_)
        ) {
            self.period = self.period.wrapping_add(1).max(1);
            if let Some(mut p) = self.queues.free.pop() {
                p.id = self.period;
                p.source.copy_from_slice(input);
                p.events.clear();
                p.events.extend_from_slice(events);
                let _ = self.queues.work.push(p);
                self.worker.unpark();
            }
        }
        status
    }
}
