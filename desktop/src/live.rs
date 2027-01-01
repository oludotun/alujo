//! Desktop transport and driver adapter. Clients send commands to a single
//! feeder. Only that feeder owns CPAL and the pull graph. The callback only
//! touches the bounded packet queue and atomics in output::Bus.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
use alujo_kernel::Stereo;
use alujo_studio::{audio, engine, model::*};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering::*, mpsc},
    thread,
    time::{Duration, Instant},
};
mod diagnostics;
mod meters;
mod output;
#[cfg(windows)]
pub(crate) use output::cable_sweep;
#[cfg(windows)]
pub use output::exclusive::capabilities as exclusive_capabilities;
mod plans;
mod priority;
mod reports;
mod transport;
pub use diagnostics::diagnostics;
use output::{Bus, DEPTH, FRAMES, Output, Packet};
use plans::{Old, Plans};
use reports::{Bank, Reporter};
use transport::{Player, Preview, Transport};

const AUDIT: bool = cfg!(any(feature = "rt-audit", test));

/// Keep the allocator shim out of released desktop binaries.
#[inline]
fn audit(f: impl FnOnce()) -> u64 {
    #[cfg(any(feature = "rt-audit", test))]
    {
        allocation_counter::measure(f).count_total
    }
    #[cfg(not(any(feature = "rt-audit", test)))]
    {
        f();
        0
    }
}

type Pair = Arc<alujo_studio::versions::Comparison>;
enum Request {
    Compare(Pair, bool),
    #[cfg(test)]
    Stall(Duration, mpsc::Sender<usize>),
    Project(Arc<Project>, PathBuf, Instant, usize),
    Command(Value),
}
pub struct Live {
    tx: mpsc::Sender<Request>,
    feeder: thread::Thread,
    revision: usize,
    reports: mpsc::Receiver<Value>,
    latest: std::cell::RefCell<Value>,
    before_submit_us: u64,
    dispatch_wait_us: u64,
}
impl Default for Live {
    fn default() -> Self {
        Self::new()
    }
}
impl Live {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let (back, reports) = mpsc::sync_channel(1);
        let feeder = thread::spawn(move || Feeder::new().run(rx, back));
        Self {
            tx,
            feeder: feeder.thread().clone(),
            revision: 0,
            reports,
            before_submit_us: 0,
            dispatch_wait_us: 0,
            latest: std::cell::RefCell::new(json!({"playing":false,"tick":0,"volume":0.65})),
        }
    }
    pub fn update(&mut self, p: Arc<Project>, root: &Path) {
        let now = Instant::now();
        self.update_received(p, root, now, now)
    }
    pub(crate) fn update_received(
        &mut self,
        p: Arc<Project>,
        root: &Path,
        received: Instant,
        dispatched: Instant,
    ) {
        let submitted = Instant::now();
        self.before_submit_us = submitted.duration_since(received).as_micros() as u64;
        self.dispatch_wait_us = dispatched.duration_since(received).as_micros() as u64;
        self.revision += 1;
        let _ = self
            .tx
            .send(Request::Project(p, root.into(), submitted, self.revision));
        self.feeder.unpark();
    }
    pub(crate) fn compare(&mut self, pair: Pair, b: bool) {
        let _ = self.tx.send(Request::Compare(pair, b));
        self.feeder.unpark();
    }
    pub fn command(&mut self, cmd: Value) {
        let _ = self.tx.send(Request::Command(cmd));
        self.feeder.unpark();
    }
    fn latest_report(&self) -> std::cell::RefMut<'_, Value> {
        let mut latest = self.latest.borrow_mut();
        match self.reports.try_recv() {
            Ok(status) => *latest = status,
            Err(mpsc::TryRecvError::Disconnected) => {
                latest["error"] = "Audio feeder stopped".into()
            }
            _ => (),
        }
        latest
    }
    pub(crate) fn is_playing(&self) -> bool {
        self.latest_report()["playing"] == true
    }
    pub fn status(&self) -> Value {
        let mut latest = self.latest_report();
        if AUDIT {
            // Pair timings only when this exact update is being consumed.
            latest["submitted_revision"] = self.revision.into();
            let applied = latest["applied_revision"] == self.revision;
            latest["before_submit_us"] = applied.then_some(self.before_submit_us).into();
            latest["dispatch_wait_us"] = applied.then_some(self.dispatch_wait_us).into();
        }
        latest.clone()
    }
}

#[test]
fn edit_timing_belongs_only_to_the_applied_revision() {
    // Use in-memory channels only. No feeder or endpoint is needed.
    let (tx, _commands) = mpsc::channel();
    let (back, reports) = mpsc::channel();
    let mut live = Live {
        tx,
        feeder: thread::current(),
        revision: 0,
        reports,
        latest: std::cell::RefCell::new(json!({"playing":false})),
        before_submit_us: 0,
        dispatch_wait_us: 0,
    };
    let dispatched = Instant::now();
    live.update_received(
        Arc::new(Project::default()),
        Path::new("."),
        dispatched - Duration::from_millis(7),
        dispatched,
    );
    back.send(json!({"playing":true,"applied_revision":0}))
        .unwrap();
    assert!(live.is_playing());
    let stale = live.status();
    assert!(stale["before_submit_us"].is_null());
    assert!(stale["dispatch_wait_us"].is_null());
    back.send(json!({"playing":true,"applied_revision":1}))
        .unwrap();
    let matched = live.status();
    assert_eq!(matched["dispatch_wait_us"], 7000);
    assert!(matched["before_submit_us"].as_u64().unwrap() >= 7000);
}

// An ordinary callback consumes about four packets. Detect a second
// period of debt before the queue empties. Initial priming and the
// intentional drain for edits must not look like render pressure.
#[derive(Default)]
struct Refill {
    armed: bool,
    urgent: bool,
    episodes: usize,
    packets: usize,
}
impl Refill {
    fn observe(&mut self, target: Option<usize>, queued: usize, period: usize) {
        let Some(depth) = target else {
            self.armed = false;
            self.urgent = false;
            return;
        };
        if queued >= depth {
            self.armed = true;
            self.urgent = false;
        } else if self.armed
            && !self.urgent
            && depth - queued >= (2 * period).div_ceil(FRAMES).min(depth / 2).max(1)
        {
            self.urgent = true;
            self.episodes += 1;
        }
    }
}
struct Feeder {
    refill: Refill,
    project: Arc<Project>,
    root: PathBuf,
    settings: Transport,
    bus: Arc<Bus>,
    driver: Option<Output>,
    choice: Arc<str>,
    requested_frames: u32,
    baseline_starved: usize,
    devices: Arc<Vec<String>>,
    graph: Option<Box<Player>>,
    plans: Plans,
    fade: Option<Box<Old>>,
    submitted: Instant,
    revision: usize,
    applied: usize,
    tail: usize,
    rewriting: usize,
    applied_at: Option<Instant>,
    edits: usize,
    fast: usize,
    transfers: usize,
    swap_us: usize,
    worst: usize,
    allow_mix: bool,
    preview: Option<Preview>,
    auditions: transport::Auditions,
    tick: i64,
    playing: bool,
    finished: bool,
    dirty: bool,
    count: bool,
    selected: Arc<str>,
    taps: Bank,
    error: Arc<str>,
    retry: Instant,
    last_callback: Instant,
    callbacks: usize,
    start_frames: usize,
    last_interaction: usize,
    driver_failures: usize,
    work: Duration,
    produced: usize,
    priority: bool,
    render_overruns: usize,
}
impl Feeder {
    fn new() -> Self {
        let p = Arc::new(Project::default());
        let now = Instant::now();
        Self {
            taps: Bank::new(&p, ""),
            plans: Plans::new(),
            fade: None,
            submitted: now,
            revision: 0,
            applied: 0,
            tail: 0,
            rewriting: 0,
            applied_at: None,
            edits: 0,
            fast: 0,
            transfers: 0,
            swap_us: 0,
            worst: 0,
            allow_mix: false,
            project: p,
            root: PathBuf::new(),
            settings: Transport::default(),
            bus: Arc::default(),
            driver: None,
            choice: "System default".into(),
            devices: Arc::new(output::names(false)),
            requested_frames: FRAMES as u32,
            baseline_starved: 0,
            refill: Refill::default(),
            graph: None,
            preview: None,
            auditions: transport::Auditions::new(),
            tick: 0,
            playing: false,
            finished: false,
            dirty: false,
            count: false,
            selected: "".into(),
            error: "".into(),
            retry: now,
            last_callback: now,
            callbacks: 0,
            start_frames: 0,
            last_interaction: 0,
            driver_failures: 0,
            work: Duration::ZERO,
            produced: 0,
            priority: false,
            render_overruns: 0,
        }
    }
    // Driver latency is downstream of Reader and cannot feed its queue.
    // During uninterrupted playback cover a 40 ms stall plus the largest
    // callback seen on this stream, up to the fixed packet capacity.
    fn sustained_reserve(&self) -> Option<usize> {
        if !self.playing || output::is_dedicated(&self.choice) {
            return None;
        }
        let rate = self.rate() as usize;
        let quiet_since = self.start_frames.max(self.last_interaction);
        let largest = self.bus.max_buffer.load(Relaxed);
        if largest * 1000 < rate * 8
            || self.bus.frames.load(Acquire).saturating_sub(quiet_since) < 2 * rate
        {
            return None;
        }
        // A shorter endpoint write leaves more audio under our control.
        // Keep the full reserve even when every observed request is 480.
        if self.bus.shared.load(Acquire) {
            return Some(DEPTH);
        }
        let guard = (rate * 40).div_ceil(1000);
        Some((guard + largest).div_ceil(FRAMES).min(DEPTH))
    }
    fn prime_depth(&self) -> usize {
        let n = self.bus.buffer.load(Relaxed);
        let n = if n == 0 { 480 } else { n };
        // Shared-mode drivers can consume several periods in a burst
        // while the stream settles. Base this reserve on delivered frames,
        // not wall time spent compiling a project before the first callback.
        let rate = self.rate() as usize;
        let delivered = self.bus.frames.load(Acquire);
        let played = delivered.saturating_sub(self.start_frames);
        if output::is_exclusive(&self.choice) {
            // Keep at least a full endpoint refill in editable packets.
            let periods = output::exclusive_periods(rate, n);
            return (periods * n).div_ceil(FRAMES).clamp(3, DEPTH);
        }
        if output::is_dedicated(&self.choice) {
            // One period is already on the driver. Round only after
            // computing the complete reserve to avoid an extra packet per
            // period when a 128-frame request is aligned to 144 or 160.
            let recovering = self.bus.starved.load(Relaxed) > self.baseline_starved;
            let reserve = if played < rate / 4 || recovering {
                4 * n
            } else {
                2 * n + FRAMES / 2
            };
            return reserve.div_ceil(FRAMES).clamp(3, DEPTH);
        }
        if played < rate / 4 && n * 1000 >= rate * 8 {
            return (4 * n.div_ceil(FRAMES)).min(DEPTH);
        }
        if let Some(depth) = self.sustained_reserve() {
            return depth;
        }
        if self.bus.playing.load(Acquire)
            && self.bus.latency.load(Relaxed) >= 25_000
            && self.bus.starved.load(Relaxed) == self.baseline_starved
        {
            n.div_ceil(FRAMES).clamp(4, DEPTH)
        } else {
            (2 * n.div_ceil(FRAMES) + 1).clamp(4, DEPTH)
        }
    }
    fn rate(&self) -> u32 {
        self.driver
            .as_ref()
            .map_or(self.project.sample_rate, |x| x.rate)
    }
    fn locate(&mut self, tick: i64) {
        self.tick = tick.clamp(0, self.project.end_tick().max(0));
        self.plans.cancel();
        if let Some(old) = self.fade.take() {
            self.plans.dispose(old)
        }
        self.graph = None;
        self.bus.clear();
        self.refill.observe(None, 0, 0);
        self.rewriting = 0;
        self.start_frames = self.bus.frames.load(Acquire);
        self.finished = false;
        self.dirty = self.playing;
        self.allow_mix = false;
    }
    fn request(&mut self, req: Request) -> Result<(), String> {
        let cmd = match req {
            #[cfg(test)]
            Request::Stall(duration, reply) => {
                let queued = self.bus.queue.len() * FRAMES;
                thread::sleep(duration);
                let _ = reply.send(queued);
                return Ok(());
            }
            Request::Project(p, path, submitted, revision) => {
                self.last_interaction = self.bus.frames.load(Acquire);
                if p.sample_rate != self.project.sample_rate {
                    self.driver = None;
                    self.locate(self.tick);
                    self.preview = None
                }
                self.allow_mix = self
                    .graph
                    .as_ref()
                    .is_some_and(|g| g.compatible_mix(&path, &self.settings));
                self.plans.release(std::mem::replace(&mut self.project, p));
                self.root = path;
                self.submitted = submitted;
                self.revision = revision;
                if self.playing
                    && self.project.length == 0
                    && self.project.clips.is_empty()
                    && self.project.sections.is_empty()
                {
                    self.playing = false;
                    self.locate(0);
                }

                self.dirty = self.playing;
                return Ok(());
            }
            Request::Compare(pair, b) => {
                if self.playing {
                    return Err("Stop song playback before comparing".into());
                }
                if let Some(voice) = &mut self.preview
                    && voice.select(&pair, b)
                {
                    return Ok(());
                }
                self.auditions.cancel();
                self.locate(self.tick);
                self.open()?;
                self.preview = Some(Preview::comparison(pair, self.rate(), b));
                return Ok(());
            }
            Request::Command(v) => v,
        };
        let tick = cmd["tick"].as_i64().unwrap_or(self.tick);
        let enabled = cmd["enabled"].as_bool().unwrap_or(true);
        let op = cmd["op"].as_str().unwrap_or_default();
        if matches!(
            op,
            "prepare_edit" | "gesture" | "preview" | "audition" | "metronome" | "loop" | "select"
        ) {
            // Let the reader drain already-rendered audio in order. Clearing
            // or truncating the queue would skip samples on the next edit.
            self.last_interaction = self.bus.frames.load(Acquire);
        }
        match op {
            "prepare_edit" => (),
            "play" => {
                if self.preview.as_ref().is_some_and(Preview::is_pair) {
                    self.preview = None
                }
                self.playing = true;
                self.count = true;
                self.locate(tick)
            }
            "pause" | "stop" => {
                self.playing = false;
                self.preview = None;
                self.auditions.cancel();
                self.locate(if cmd["op"] == "stop" { 0 } else { self.tick });
            }
            "locate" => self.locate(tick),
            "loop" => {
                self.allow_mix = false;
                self.settings.repeat = enabled;
                self.settings.start = cmd["start"].as_i64().unwrap_or(0);
                self.settings.end = cmd["end"].as_i64().unwrap_or(0);
                self.dirty = self.playing;
            }
            "gesture" => {
                self.revisit();
                if let Some(graph) = &mut self.graph {
                    graph.gesture(
                        cmd["track"].as_str().unwrap_or_default(),
                        cmd["param"].as_str().unwrap_or_default(),
                        cmd["value"].as_f64().ok_or("Missing gesture value")?,
                    )
                }
            }
            "metronome" => self.settings.metro = enabled,
            "count_in" => self.settings.beats = cmd["beats"].as_u64().unwrap_or(0).min(16),
            "volume" => self.bus.volume.store(
                (cmd["value"].as_f64().unwrap_or(0.65).clamp(0., 1.) as f32).to_bits(),
                Release,
            ),
            "select" => self.selected = cmd["track"].as_str().unwrap_or_default().into(),
            "device" => {
                if let Some(value) = cmd.get("frames") {
                    let Some(n @ (128 | 256 | 512 | 1024)) = value.as_u64() else {
                        return Err("Choose 128, 256, 512 or 1024 frames".into());
                    };
                    self.requested_frames = n as u32;
                }
                self.choice = cmd["name"].as_str().unwrap_or("System default").into();
                self.driver = None;
                self.retry = Instant::now();
                self.locate(self.tick);
                if !output::is_dedicated(&self.choice) {
                    self.open()?;
                }
            }
            "devices" => {
                if self.playing || self.preview.is_some() {
                    return Err("Stop before refreshing audio devices".into());
                }
                self.devices = Arc::new(output::names(cmd["asio"] == true));
            }
            "compare_stop" if !self.preview.as_ref().is_some_and(Preview::is_pair) => (),
            "compare_stop" | "preview_stop" | "stop_preview" => {
                self.preview = None;
                self.auditions.cancel();
                if !self.playing {
                    self.locate(self.tick)
                }
            }
            "preview" | "audition" => {
                self.auditions
                    .start(self.project.clone(), self.root.clone(), cmd);
            }
            _ => return Err("Unknown transport action".into()),
        }
        Ok(())
    }
    fn open(&mut self) -> Result<(), String> {
        if self.driver.is_none() {
            self.bus.failed.store(false, Release);
            // Do not use timestamps or a period from a disconnected driver
            // when choosing the replacement stream's priming target.
            self.bus.buffer.store(0, Relaxed);
            self.bus.latency.store(0, Relaxed);
            self.bus.shared.store(false, Release);
            self.bus.stream_us.store(0, Relaxed);
            self.bus.min_buffer.store(usize::MAX, Relaxed);
            self.bus.max_buffer.store(0, Relaxed);
            self.baseline_starved = self.bus.starved.load(Relaxed);
            self.retry = Instant::now() + Duration::from_secs(2);
            self.driver = Some(Output::open(
                &self.choice,
                self.project.sample_rate,
                self.requested_frames,
                &self.bus,
            )?);
            self.last_callback = Instant::now();
            self.error = "".into();
        }
        Ok(())
    }
    // Only the callback owns the current partially read packet. The unclaimed
    // suffix may be re-rendered from the exact state before its first sample.
    fn editable(&self) -> usize {
        let Some(g) = self.graph.as_ref() else {
            return 0;
        };
        if self.fade.is_some()
            || self.preview.is_some()
            || !self.playing
            || self.finished
            || self.rate() != self.project.sample_rate
            || output::is_asio(&self.choice)
            || !g.compatible_mix(&self.root, &self.settings)
            || g.project().tempo != self.project.tempo
            || g.project().end_tick() != self.project.end_tick()
        {
            return 0;
        }
        self.bus
            .queue
            .len()
            .saturating_sub(self.rewriting)
            .min(g.history())
    }
    fn edit_cursor(&self) -> usize {
        self.graph
            .as_ref()
            .map_or(0, |g| g.frame() - self.editable() * FRAMES)
    }
    fn revisit(&mut self) {
        let n = self.editable();
        if n > 0 {
            self.graph.as_mut().unwrap().rewind(n);
            self.rewriting += n;
            self.bus.start_edit(self.tail - self.rewriting, self.tail);
        }
    }
    fn install(&mut self, mut plan: plans::Plan) -> Result<(), String> {
        if plan.revision != self.revision {
            return Ok(());
        }
        self.revisit();
        if let Some(mut prepared) = plan.new.take() {
            if let Some(old) = &mut self.graph {
                let Some(moved) = prepared.player.align(old) else {
                    // A loop wrapped, or the producer got too far ahead.
                    // Retry with a fresh cursor while playback keeps going.
                    self.plans.dispose(prepared);
                    return Plans::submit(self, false);
                };
                self.transfers += moved;
                self.edits += 1;
                std::mem::swap(old, &mut prepared.player);
                std::mem::swap(&mut self.taps, &mut prepared.taps);
                self.taps.active.dsp_allocations = prepared.taps.active.dsp_allocations;
                prepared.remaining = (self.rate() as usize + 50) / 100;
                self.fade = Some(prepared);
            } else {
                self.bus.frame.store(prepared.player.frame(), Release);
                self.graph = Some(prepared.player);
                let allocations = self.taps.active.dsp_allocations;
                self.taps = prepared.taps;
                self.taps.active.dsp_allocations = allocations;
            }
        } else {
            let Some(graph) = self.graph.as_mut() else {
                return Plans::submit(self, false);
            };
            let previous = graph.project().clone();
            if !graph.patch(plan.project) {
                return Plans::submit(self, false);
            }
            self.plans.release(previous);
            self.fast += 1;
        }
        self.swap_us = plan.submitted.elapsed().as_micros() as usize;
        self.applied = plan.revision;
        self.applied_at = AUDIT.then_some(plan.submitted);
        self.error = "".into();
        Ok(())
    }
    fn check_driver(&mut self) {
        let count = self.bus.callbacks.load(Acquire);
        if self.callbacks != count {
            self.callbacks = count;
            self.last_callback = Instant::now()
        }
        if self.driver.is_some()
            && (self.bus.failed.load(Acquire)
                || self.last_callback.elapsed() > Duration::from_secs(2))
        {
            self.driver_failures += 1;
            self.driver = None;
            self.error = "Output interrupted. Retrying…".into();
            self.retry = Instant::now() + Duration::from_millis(500);
            self.locate(self.tick);
        }
    }
    fn produce(&mut self) -> Result<(), String> {
        if self.bus.done.load(Acquire) && self.finished {
            self.playing = false;
            self.graph = None;
            self.bus.clear();
            self.finished = false;
            self.tick = 0;
        }
        match self.auditions.poll(self.rate()) {
            Ok(Some(mut preview)) => {
                if !self.playing {
                    self.locate(self.tick)
                }
                self.open()?;
                preview.output_rate(self.rate());
                self.preview = Some(preview);
                self.finished = false;
            }
            Err(msg) => self.error = msg.into(),
            _ => (),
        }
        if !self.playing && self.preview.is_none() {
            if output::is_dedicated(&self.choice) {
                self.driver = None
            }
            return Ok(());
        }
        if self.driver.is_none() {
            if Instant::now() < self.retry {
                return Ok(());
            }
            self.open()?;
        }
        if self.dirty {
            self.dirty = false;
            Plans::submit(self, self.allow_mix)?;
            self.count = false;
        }
        if self.fade.is_none() && self.accept_edits() {
            match self.plans.poll() {
                Ok(Some(plan)) => self.install(plan)?,
                Err(e) if self.graph.is_some() => self.error = e.into(),
                Err(e) => return Err(e),
                _ => {}
            }
        }
        if self.graph.is_none() && self.preview.is_none() {
            return Ok(());
        }
        if self.finished {
            return Ok(());
        }
        let queued = self.bus.queue.len();
        self.refill.observe(
            self.sustained_reserve(),
            queued,
            self.bus.max_buffer.load(Relaxed),
        );
        if self.rewriting == 0 && queued >= self.prime_depth() {
            // The first hardware callback can shrink the target while
            // priming. Do not park forever with a full, stopped queue.
            self.bus.playing.store(true, Release);
            return Ok(());
        }
        self.bus.begin_packet();
        let mut packet = Packet {
            ticket: self.tail - self.rewriting,
            generation: self.bus.generation.load(Acquire),
            revision: self.applied,
            submitted: self.applied_at,
            rate: self.rate(),
            ..Default::default()
        };
        let rate = self.rate();
        if let Some(graph) = &mut self.graph {
            let now = Instant::now();
            let urgent = self.refill.urgent && self.rewriting == 0;
            self.refill.packets += usize::from(urgent);
            graph.refill_priority(urgent);
            let record = !urgent
                && self.fade.is_none()
                && self.preview.is_none()
                && !output::is_asio(&self.choice)
                && rate == self.project.sample_rate;
            let allocations = audit(|| graph.remember(record));
            self.taps.active.dsp_allocations += allocations;
            graph.fill(
                &mut packet,
                rate,
                self.settings.metro,
                &mut self.taps.active,
            )?;

            if let Some(old) = &mut self.fade {
                let mut prior = Packet::default();
                let allocations = old.taps.active.dsp_allocations;
                old.player
                    .fill(&mut prior, rate, self.settings.metro, &mut old.taps.active)?;
                self.taps.active.dsp_allocations += old.taps.active.dsp_allocations - allocations;
                plans::crossfade(
                    &mut packet,
                    &prior,
                    &mut old.remaining,
                    (rate as usize + 50) / 100,
                );
                if old.remaining == 0 || packet.last {
                    self.plans.dispose(self.fade.take().unwrap())
                }
            }
            let elapsed = now.elapsed();
            if elapsed.as_secs_f64() * rate as f64 > FRAMES as f64 {
                self.render_overruns += 1;
            }
            self.work += elapsed;
            self.produced += packet.count;
            if packet.last {
                self.graph = None
            }
            self.worst = self.worst.max(elapsed.as_micros() as usize);
        }
        if let Some(voice) = &mut self.preview
            && !voice.overlay(&mut packet)
        {
            self.preview = None
        }
        packet.last = self.preview.is_none() && self.graph.is_none();
        self.finished = packet.last;
        if self.rewriting > 0 {
            self.bus.replace(packet);
            self.rewriting -= 1;
            if self.finished {
                self.rewriting = 0;
            }
        } else {
            self.bus
                .queue
                .push(packet)
                .map_err(|_| "Playback queue full")?;
            self.tail += 1;
        }
        if self.plans.waiting() {
            self.plans.cursor.store(self.edit_cursor(), Release);
        }
        self.bus.end_packet();
        // Start only when the full reserve is available, even if WASAPI
        // requests a larger period than its nominal 10 ms.
        let queued = self.bus.queue.len();
        if self.finished || queued >= self.prime_depth() {
            self.refill.observe(
                self.sustained_reserve(),
                queued,
                self.bus.max_buffer.load(Relaxed),
            );
            self.bus.playing.store(true, Release)
        }
        Ok(())
    }
    // Do not restart a partially rendered range. A third edit could
    // otherwise evict the last complete version or make a partial range
    // look complete. The reader never waits. It wakes us after consumption.
    fn accept_edits(&self) -> bool {
        self.rewriting == 0 && !self.bus.reading.load(SeqCst)
    }
    fn process_requests(&mut self, rx: &mpsc::Receiver<Request>) -> bool {
        for _ in 0..64 {
            if !self.accept_edits() {
                break;
            }
            match rx.try_recv() {
                Ok(req) => {
                    if let Err(e) = self.request(req) {
                        self.error = e.into()
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        }
        true
    }
    fn run(mut self, rx: mpsc::Receiver<Request>, tx: mpsc::SyncSender<Value>) {
        let reporter = Reporter::start(self.bus.clone(), tx);
        let _ = self.bus.feeder.set(thread::current());
        self.priority = priority::promote();
        let period = Duration::from_secs_f64(1. / 60.);
        let mut next = Instant::now();
        loop {
            if !self.process_requests(&rx) {
                return;
            }
            if let Err(e) = self.produce() {
                self.bus.cancel_packet();
                self.error = e.into();
                if self.driver.is_some() {
                    self.playing = false;
                    self.preview = None;
                    self.auditions.cancel();
                    self.locate(self.tick)
                }
            }
            let now = Instant::now();
            if now >= next {
                self.check_driver();
                if let Some(graph) = &self.graph {
                    self.tick = graph.tick(self.bus.frame.load(Acquire))
                }
                reporter.send(&mut self);
                next = now + period;
            }
            // Signals from CPAL packet consumption, UI requests and the plan
            // compiler interrupt this wait. The timeout is only for telemetry.
            if self.finished
                || (self.rewriting == 0 && self.bus.queue.len() >= self.prime_depth())
                || (self.graph.is_none() && (self.plans.waiting() || self.preview.is_none()))
                || (self.driver.is_none() && self.retry > Instant::now())
            {
                thread::park_timeout(next.saturating_duration_since(Instant::now()));
            }
        }
    }
}

#[test]
fn third_edit_waits_for_the_refill_and_callback_snapshot() {
    let mut f = Feeder::new();
    let (tx, rx) = mpsc::channel();
    f.rewriting = 3;
    f.bus.frames.store(1234, Release);
    tx.send(Request::Command(json!({
        "op":"gesture","param":"gain","value":0.5
    })))
    .unwrap();
    assert!(f.process_requests(&rx));
    assert_ne!(f.last_interaction, 1234);
    f.bus.reading.store(true, SeqCst);
    f.rewriting = 0;
    assert!(f.process_requests(&rx));
    assert_ne!(f.last_interaction, 1234);
    f.bus.reading.store(false, SeqCst);
    assert!(f.process_requests(&rx));
    assert_eq!(f.last_interaction, 1234);
}

#[test]
fn dedicated_queue_handles_aligned_periods_and_underruns() {
    let mut f = Feeder::new();
    f.choice = "WASAPI exclusive · test".into();
    f.bus.buffer.store(144, Relaxed);
    assert_eq!(f.prime_depth(), 7);
    f.bus.frames.store(48000, Release);
    assert_eq!(f.prime_depth(), 7);
    f.bus.buffer.store(160, Relaxed);
    assert_eq!(f.prime_depth(), 8);
    f.bus.buffer.store(512, Relaxed);
    assert_eq!(f.prime_depth(), 8);
    f.choice = "ASIO · test".into();
    f.bus.buffer.store(144, Relaxed);
    f.bus.frames.store(0, Release);
    assert_eq!(f.prime_depth(), 5);
    f.bus.frames.store(48000, Release);
    assert_eq!(f.prime_depth(), 3);
    f.bus.buffer.store(160, Relaxed);
    assert_eq!(f.prime_depth(), 3);
    f.bus.starved.store(1, Relaxed);
    assert_eq!(f.prime_depth(), 5);
    f.choice = "ASIO · test".into();
    f.bus.buffer.store(1024, Relaxed);
    assert_eq!(f.prime_depth(), DEPTH);
    assert!(
        f.request(Request::Command(json!({"op":"device","frames":0})))
            .is_err()
    );
}
#[test]
fn startup_reserve_follows_delivered_audio_and_resets_on_seek() {
    let mut f = Feeder::new();
    f.bus.buffer.store(441, Relaxed);
    f.bus.latency.store(32_000, Relaxed);
    f.bus.playing.store(true, Release);
    assert_eq!(f.prime_depth(), 16);
    f.bus.frames.store(f.rate() as usize / 4, Release);
    assert_eq!(f.prime_depth(), 4);
    f.locate(0);
    assert_eq!(f.prime_depth(), 16);
    f.bus.buffer.store(128, Relaxed);
    assert_eq!(f.prime_depth(), 4);
}

#[test]
fn shared_reserve_yields_to_edits_and_recovers_after_quiet_playback() {
    let mut f = Feeder::new();
    f.playing = true;
    f.project = Arc::new(Project {
        length: 16 * alujo_time::PPQ,
        sample_rate: 48000,
        ..Default::default()
    });
    f.bus.playing.store(true, Release);
    f.bus.latency.store(32_000, Relaxed);
    f.bus.buffer.store(480, Relaxed);
    f.bus.max_buffer.store(1056, Relaxed);
    f.bus.frames.store(96000, Release);
    assert_eq!(f.prime_depth(), 24);
    let generation = f.bus.generation.load(Acquire);
    f.request(Request::Command(json!({"op":"prepare_edit"})))
        .unwrap();
    assert_eq!(f.prime_depth(), 4);
    f.bus.frames.fetch_add(96000, Release);
    assert_eq!(f.prime_depth(), 24);
    f.request(Request::Command(
        json!({"op":"gesture","track":"test","param":"pan","value":0.}),
    ))
    .unwrap();
    assert_eq!(f.prime_depth(), 4);
    assert_eq!(f.bus.generation.load(Acquire), generation);
    f.bus.frames.fetch_add(96000, Release);
    assert_eq!(f.prime_depth(), 24);
    f.request(Request::Project(
        f.project.clone(),
        PathBuf::new(),
        Instant::now(),
        1,
    ))
    .unwrap();
    assert_eq!(f.prime_depth(), 4);
    f.bus.frames.fetch_add(96000, Release);
    assert_eq!(f.prime_depth(), 24);
    f.bus.buffer.store(128, Relaxed);
    f.bus.max_buffer.store(128, Relaxed);
    assert_eq!(f.prime_depth(), 4);
}

#[test]
fn refill_needs_a_primed_reserve_and_ends_on_recovery_or_edit() {
    let mut refill = Refill::default();
    for queued in 0..=24 {
        refill.observe(Some(24), queued, 480);
        assert!(!refill.urgent);
    }
    refill.observe(Some(24), 20, 480);
    assert!(!refill.urgent);
    for queued in [16, 13, 20, 23] {
        refill.observe(Some(24), queued, 480);
        assert!(refill.urgent);
    }
    refill.observe(Some(24), 24, 480);
    assert!(!refill.urgent);
    assert_eq!(refill.episodes, 1);
    refill.observe(Some(24), 12, 480);
    refill.observe(None, 10, 480);
    refill.observe(Some(24), 8, 480);
    assert!(!refill.urgent);
    assert_eq!(refill.episodes, 2);
}

#[test]
fn urgent_refill_preserves_pcm_and_restarts_edit_history() {
    let p = Arc::new(plans::fifty::fixture(false));
    let make = || {
        Player::prepare(
            p.clone(),
            Path::new("."),
            0,
            &Transport::default(),
            false,
            None,
        )
        .unwrap()
    };
    let (mut player, mut reference) = (make(), make());
    let mut taps = meters::Taps::new(&p, String::new());
    for i in 0..32 {
        let urgent = (5..21).contains(&i);
        player.refill_priority(urgent);
        assert_eq!(audit(|| player.remember(!urgent)), 0);
        let (mut got, mut expected) = (Packet::default(), Packet::default());
        player.fill(&mut got, 48000, false, &mut taps).unwrap();
        reference
            .fill(&mut expected, 48000, false, &mut taps)
            .unwrap();
        assert_eq!(got.audio, expected.audio);
        assert_eq!(got.end_frame, expected.end_frame);
        if urgent {
            assert_eq!(player.history(), 0);
        }
    }
    assert_eq!(player.history(), 11);
    assert_eq!(taps.dsp_allocations, 0);
}

#[test]
#[ignore = "opens the shared output muted, requires a 48 kHz device with 10 ms periods"]
fn shared_output_tolerates_delayed_feeder() {
    let mut live = Live::new();
    live.command(json!({"op":"volume","value":0.0}));
    live.update(Arc::new(plans::fifty::fixture(false)), Path::new("."));
    live.command(json!({"op":"loop","enabled":true}));
    live.command(json!({"op":"play"}));
    let started = Instant::now();
    loop {
        let s = live.status();
        if s["frames"].as_u64().unwrap_or_default() >= 144000 {
            assert_eq!(s["volume"], 0.);
            assert_eq!(s["rate"], 48000);
            assert_eq!(s["buffer"], 480);
            assert_eq!(s["dropouts"], 0);
            eprintln!(
                "{}: {} frames queued target",
                s["device"], s["queue_target"]
            );
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{}",
            s["error"]
        );
        thread::sleep(Duration::from_millis(20));
    }
    for ms in [20, 38, 20, 38, 20, 38] {
        let (reply, rx) = mpsc::channel();
        live.tx
            .send(Request::Stall(Duration::from_millis(ms), reply))
            .unwrap();
        live.feeder.unpark();
        let frames = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        eprintln!("Paused producer for {ms} ms starting with {frames} queued frames");
        thread::sleep(Duration::from_millis(400));
    }
    let _ = live.status();
    thread::sleep(Duration::from_millis(100));
    let s = live.status();
    live.command(json!({"op":"stop"}));
    eprintln!(
        "{} callbacks, {} underruns, {} missing frames, gaps {}",
        s["callbacks"], s["underruns"], s["gap_frames"], s["recent_gaps"]
    );
    assert_eq!(s["playing"], true);
    assert_eq!(s["volume"], 0.);
    assert_eq!(s["dropouts"], 0);
    assert_eq!(s["gap_frames"], 0);
    assert!(s["urgent_refills"].as_u64().unwrap() > 0);
    assert!(s["urgent_packets"].as_u64().unwrap() > 0);
    assert!(s["max_silence"].as_u64().unwrap() < 48);
    assert_eq!(s["allocations"], 0);
    assert_eq!(s["dsp_allocations"], 0);
}
