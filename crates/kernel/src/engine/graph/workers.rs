//! Bounded persistent workers for the independent first level of the live DAG.
//! Each worker owns its node and its staging block while rendering. The
//! feeder also executes unclaimed work and publishes only in compiled order.
use super::*;
use crossbeam_queue::ArrayQueue;
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
    thread,
};

pub(super) struct Task(Option<Box<Job>>);
impl Task {
    pub fn new(node: Node) -> Self {
        let inserts = vec![0; node.chain.len()];
        Self(Some(Box::new(Job {
            node,
            stage: Vec::new(),
            index: 0,
            offset: 0,
            rate: 0.,
            fault: None,
            timing: Timing {
                clock: || 0,
                start: 0,
                source: 0,
                begin: 0,
                next: 0,
                inserts,
            },
            elapsed: 0,
        })))
    }
    pub fn into_node(self) -> Node {
        self.0.unwrap().node
    }
}
impl Deref for Task {
    type Target = Node;
    fn deref(&self) -> &Node {
        &self.0.as_ref().unwrap().node
    }
}
impl DerefMut for Task {
    fn deref_mut(&mut self) -> &mut Node {
        &mut self.0.as_mut().unwrap().node
    }
}
struct Timing {
    clock: fn() -> u64,
    start: u64,
    source: u64,
    begin: u64,
    next: usize,
    inserts: Vec<u64>,
}
impl Monitor for Timing {
    fn begin(&mut self, _: &str) {
        self.begin = (self.clock)()
    }
    fn source(&mut self, _: &str) {
        self.source = (self.clock)().saturating_sub(self.start)
    }
    fn insert(&mut self, _: &str) {
        self.inserts[self.next] = (self.clock)().saturating_sub(self.begin);
        self.next += 1;
    }
}
struct Job {
    node: Node,
    stage: Vec<Scratch>,
    index: usize,
    offset: usize,
    rate: f64,
    timing: Timing,
    elapsed: u64,
    fault: Option<Fault>,
}
impl Job {
    fn run(&mut self) {
        self.timing.next = 0;
        self.timing.start = (self.timing.clock)();
        self.fault = self
            .node
            .process(
                self.offset,
                self.rate,
                &[],
                &mut self.stage,
                &mut self.timing,
            )
            .err();
        self.elapsed = (self.timing.clock)().saturating_sub(self.timing.start);
    }
}
type Completed = Arc<ArrayQueue<Box<Job>>>;
type Ready = ArrayQueue<(Box<Job>, Completed)>;
struct Pool {
    jobs: Arc<Ready>,
    workers: Vec<thread::Thread>,
}
static POOL: OnceLock<Pool> = OnceLock::new();
static PRIORITY: OnceLock<fn()> = OnceLock::new();
fn worker(ready: Arc<Ready>) {
    let mut started = false;
    loop {
        let Some((mut job, done)) = ready.pop() else {
            thread::park();
            continue;
        };
        if !started && let Some(hook) = PRIORITY.get() {
            hook();
            started = true;
        }
        // Always return ownership. A processor fault silences that render
        // instead of leaving the feeder waiting forever for an absent task.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run())).is_err() {
            job.fault = Some(Fault {
                slot: job.node.slot,
                frame: job.offset,
            });
        }
        assert!(done.push(job).is_ok());
    }
}
impl Pool {
    fn create() -> Self {
        let jobs = Arc::new(ArrayQueue::new(512));
        let workers =
            std::thread::available_parallelism().map_or(0, |n| n.get().saturating_sub(1).min(7));
        let workers = (0..workers)
            .filter_map(|i| {
                let queue = jobs.clone();
                thread::Builder::new()
                    .name(format!("alujo-dsp-{i}"))
                    .spawn(move || worker(queue))
                    .ok()
                    .map(|t| t.thread().clone())
            })
            .collect();
        Self { jobs, workers }
    }
}
pub(super) struct Parallel {
    pool: &'static Pool,
    done: Completed,
    count: usize,
}
impl Parallel {
    pub fn new(g: &Graph) -> Option<Self> {
        let width = g.levels.first()?.len();
        if width < 4 {
            return None;
        }
        let pool = POOL.get_or_init(Pool::create);
        if pool.workers.is_empty() {
            return None;
        }
        Some(Self {
            pool,
            done: Arc::new(ArrayQueue::new(width)),
            count: 3.min(pool.workers.len()),
        })
    }
    pub fn priority<M: Monitor>() {
        let _ = PRIORITY.set(M::worker_start);
    }
    pub fn set_count(&mut self, threads: usize) {
        self.count = threads.saturating_sub(1).min(self.pool.workers.len())
    }
    pub fn process<M: Monitor>(
        &self,
        g: &mut Graph,
        meter: &mut M,
    ) -> std::result::Result<usize, Fault> {
        if self.count == 0 {
            return Ok(0);
        }
        let width = g.levels[0].len();
        let mut sent = 0;
        for i in 0..width {
            let mut job = g.nodes[i].0.take().unwrap();
            job.index = i;
            job.offset = g.offset;
            job.rate = g.rate as f64;
            job.timing.clock = M::clock;
            std::mem::swap(&mut job.stage, &mut g.staging[i]);
            match self.pool.jobs.push((job, self.done.clone())) {
                Ok(()) => sent += 1,
                Err((mut job, _)) => {
                    job.run();
                    g.nodes[i].0 = Some(job);
                }
            }
        }
        for t in self.pool.workers.iter().take(self.count.min(sent)) {
            t.unpark()
        }
        while sent > 0 {
            if let Some(job) = self.done.pop() {
                let i = job.index;
                g.nodes[i].0 = Some(job);
                sent -= 1;
            } else if let Some((mut job, done)) = self.pool.jobs.pop() {
                job.run();
                assert!(done.push(job).is_ok());
            } else {
                std::hint::spin_loop()
            }
        }
        for i in 0..width {
            let job = g.nodes[i].0.as_mut().unwrap();
            if let Some(f) = job.fault {
                return Err(f);
            }
            let node = &job.node;
            for (ins, &ns) in node.chain.iter().zip(&job.timing.inserts) {
                meter.insert_time(&ins.id, ns);
            }
            meter.timings(&node.id, job.elapsed, job.timing.source);
            meter.end(
                &node.id,
                g.offset,
                node.output_delay,
                if node.heard {
                    &job.stage[0].post
                } else {
                    &[[0.; 2]; BLOCK]
                },
            );
            std::mem::swap(&mut job.stage, &mut g.staging[i]);
            std::mem::swap(&mut g.scratch[node.slot], &mut g.staging[i]);
        }
        Ok(width)
    }
}
