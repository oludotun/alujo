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
pub use output::exclusive::capabilities as exclusive_capabilities;
mod transport;
pub use diagnostics::diagnostics;
use output::{Bus, DEPTH, FRAMES, Output, Packet};
use transport::{Player, Preview, Transport};

enum Request {
    Project(Arc<Project>, PathBuf),
    Command(Value),
}
pub struct Live {
    tx: mpsc::Sender<Request>,
    reports: mpsc::Receiver<Value>,
    latest: std::cell::RefCell<Value>,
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
        thread::spawn(move || Feeder::new().run(rx, back));
        Self {
            tx,
            reports,
            latest: std::cell::RefCell::new(json!({"playing":false,"tick":0,"volume":0.65})),
        }
    }
    pub fn update(&mut self, p: Arc<Project>, root: &Path) {
        let _ = self.tx.send(Request::Project(p, root.into()));
    }
    pub fn command(&mut self, cmd: Value) {
        let _ = self.tx.send(Request::Command(cmd));
    }
    pub fn status(&self) -> Value {
        let mut latest = self.latest.borrow_mut();
        match self.reports.try_recv() {
            Ok(status) => *latest = status,
            Err(mpsc::TryRecvError::Disconnected) => {
                latest["error"] = "Audio feeder stopped".into()
            }
            _ => (),
        }
        latest.clone()
    }
}

struct Feeder {
    project: Arc<Project>,
    root: PathBuf,
    settings: Transport,
    bus: Arc<Bus>,
    driver: Option<Output>,
    choice: String,
    devices: Vec<String>,
    graph: Option<Player>,
    preview: Option<Preview>,
    auditions: transport::Auditions,
    tick: i64,
    playing: bool,
    finished: bool,
    dirty: bool,
    count: bool,
    selected: String,
    taps: meters::Taps,
    analysis: meters::Analysis,
    error: String,
    retry: Instant,
    epoch: Instant,
    last_callback: Instant,
    callbacks: usize,
    recent: VecDeque<(Instant, usize, usize)>,
    dropouts: VecDeque<Value>,
    previous: [usize; 3],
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
            taps: meters::Taps::new(&p, String::new()),
            analysis: meters::Analysis::new(),
            project: p,
            root: PathBuf::new(),
            settings: Transport::default(),
            bus: Arc::default(),
            driver: None,
            choice: "System default".into(),
            devices: output::names(),
            graph: None,
            preview: None,
            auditions: transport::Auditions::new(),
            tick: 0,
            playing: false,
            finished: false,
            dirty: false,
            count: false,
            selected: String::new(),
            error: String::new(),
            retry: now,
            epoch: now,
            last_callback: now,
            callbacks: 0,
            recent: VecDeque::new(),
            dropouts: VecDeque::new(),
            previous: [0; 3],
            driver_failures: 0,
            work: Duration::ZERO,
            produced: 0,
            priority: false,
            render_overruns: 0,
        }
    }
    fn prime_depth(&self) -> usize {
        // At least one 10 ms device period plus scheduling margin. Keep the
        // horizon short for small sessions, allow burst headroom on large ones.
        if self.project.tracks.len() > 16 {
            DEPTH
        } else {
            let device = self.bus.buffer.load(Relaxed).max(480);
            (2 * device.div_ceil(FRAMES) + 4).min(DEPTH)
        }
    }
    fn rate(&self) -> u32 {
        self.driver
            .as_ref()
            .map_or(self.project.sample_rate, |x| x.rate)
    }
    fn locate(&mut self, tick: i64) {
        self.tick = tick.clamp(0, self.project.end_tick().max(0));
        self.graph = None;
        self.bus.clear();
        self.finished = false;
        self.dirty = self.playing;
    }
    fn request(&mut self, req: Request) -> Result<(), String> {
        let cmd = match req {
            Request::Project(p, path) => {
                if p.sample_rate != self.project.sample_rate {
                    self.driver = None;
                    self.preview = None
                }
                self.project = p;
                self.root = path;
                self.dirty = self.playing;
                return Ok(());
            }
            Request::Command(v) => v,
        };
        let tick = cmd["tick"].as_i64().unwrap_or(self.tick);
        let enabled = cmd["enabled"].as_bool().unwrap_or(true);
        match cmd["op"].as_str().unwrap_or_default() {
            "play" => {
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
                self.settings.repeat = enabled;
                self.settings.start = cmd["start"].as_i64().unwrap_or(0);
                self.settings.end = cmd["end"].as_i64().unwrap_or(0);
                self.dirty = self.playing;
            }
            "gesture" => {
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
            "select" => self.selected = cmd["track"].as_str().unwrap_or_default().to_string(),
            "device" => {
                self.choice = cmd["name"].as_str().unwrap_or("System default").into();
                self.driver = None;
                self.retry = Instant::now();
                self.locate(self.tick);
                if !self.choice.starts_with("WASAPI exclusive") {
                    self.open()?;
                }
            }
            "devices" => self.devices = output::names(),
            "preview_stop" | "stop_preview" => {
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
            self.retry = Instant::now() + Duration::from_secs(2);
            self.driver = Some(Output::open(
                &self.choice,
                self.project.sample_rate,
                &self.bus,
            )?);
            self.last_callback = Instant::now();
            self.error.clear();
        }
        Ok(())
    }
    fn event(&mut self, reason: &str, count: usize) {
        let slow = self.taps.worst.back().map(|x| x.2.as_str()).unwrap_or("");
        self.dropouts.push_back(json!({"time_s":self.epoch.elapsed().as_secs_f32(),"reason":reason,"count":count,"device":slow}));
        if self.dropouts.len() > 12 {
            self.dropouts.pop_front();
        }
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
            self.event("Output disconnected or stalled", 1);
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
            Err(msg) => self.error = msg,
            _ => (),
        }
        if !self.playing && self.preview.is_none() {
            if self.choice.starts_with("WASAPI exclusive") {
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
            self.locate(self.tick);
            let graph = Player::new(
                self.project.clone(),
                &self.root,
                self.tick,
                &self.settings,
                self.count,
            )?;
            self.bus.frame.store(graph.frame(), Release);
            let allocations = self.taps.dsp_allocations;
            self.taps = meters::Taps::new(&self.project, self.selected.clone());
            self.taps.dsp_allocations = allocations;
            self.graph = Some(graph);
            self.count = false;
            self.dirty = false;
            self.error.clear();
        }
        if self.finished || self.bus.queue.len() >= self.prime_depth() {
            return Ok(());
        }
        let mut packet = Packet {
            generation: self.bus.generation.load(Acquire),
            ..Default::default()
        };
        let rate = self.rate();
        if let Some(graph) = &mut self.graph {
            let now = Instant::now();
            graph.fill(&mut packet, rate, self.settings.metro, &mut self.taps)?;
            let elapsed = now.elapsed();
            if elapsed.as_secs_f64() * rate as f64 > FRAMES as f64 {
                self.render_overruns += 1;
            }
            self.work += elapsed;
            self.produced += packet.count;
            if packet.last {
                self.graph = None
            }
            let us = elapsed.as_micros() as usize;
            if let Some((t, worst, _)) = self.recent.back_mut()
                && t.elapsed().as_secs() == 0
            {
                *worst = (*worst).max(us)
            } else {
                self.recent.push_back((now, us, 0));
            }
        }
        if let Some(voice) = &mut self.preview
            && !voice.overlay(&mut packet)
        {
            self.preview = None
        }
        packet.last = self.preview.is_none() && self.graph.is_none();
        self.finished = packet.last;
        let _ = self.bus.queue.push(packet);
        if self.finished || self.bus.queue.len() >= self.prime_depth() * 3 / 4 {
            self.bus.playing.store(true, Release)
        }
        Ok(())
    }
    fn report(&mut self) -> Value {
        self.check_driver();
        if let Some(graph) = &self.graph {
            self.tick = graph.tick(self.bus.frame.load(Acquire))
        }
        self.taps
            .publish(&self.project, &self.selected, &mut self.analysis);
        let cb_peak = self.bus.max_time.swap(0, AcqRel) / 1000;
        let now = Instant::now();
        if let Some((t, _, worst)) = self.recent.back_mut()
            && t.elapsed().as_secs() == 0
        {
            *worst = (*worst).max(cb_peak)
        } else {
            self.recent.push_back((now, 0, cb_peak));
        }
        while self
            .recent
            .front()
            .is_some_and(|x| x.0.elapsed().as_secs() >= 60)
        {
            self.recent.pop_front();
        }
        let peak = self.recent.iter().map(|x| x.1).max().unwrap_or_default();
        let peak_cb = self.recent.iter().map(|x| x.2).max().unwrap_or_default();
        let totals = [
            self.bus.starved.load(Relaxed),
            self.bus.deadlines.load(Relaxed),
            self.driver_failures,
        ];
        for (i, reason) in ["Render queue starved", "Callback exceeded its deadline"]
            .iter()
            .enumerate()
        {
            if totals[i] > self.previous[i] {
                self.event(reason, totals[i] - self.previous[i]);
            }
        }
        self.previous = totals;
        let bus = &self.bus;
        let rate = self.rate();
        let load = 100. * self.work.as_secs_f64() * rate as f64 / self.produced.max(1) as f64;
        self.work = Duration::ZERO;
        self.produced = 0;
        let buffer = bus.buffer.load(Relaxed);
        let device_ms = if bus.latency.load(Relaxed) > 0 {
            bus.latency.load(Relaxed) as f64 / 1000.
        } else {
            1000. * buffer as f64 / rate as f64
        };
        let queue_ms = 1000. * (bus.queue.len() * FRAMES) as f64 / rate as f64;
        let graph_ms = 1000. * self.graph.as_ref().map_or(0, |p| p.latency) as f64
            / self.project.sample_rate as f64;
        let t = &self.settings;
        let meters = if self.playing {
            &self.taps.levels_json
        } else {
            &Value::Null
        };
        json!({
            "tick":self.tick,"playing":self.playing,"preview":self.preview.is_some(),"loop":t.repeat,"start":t.start,"end":t.end,
            "metronome":t.metro,"count_in":t.beats,"volume":bus.gain(),"load":load,"rate":rate,"latency_ms":device_ms+queue_ms+graph_ms,
            "device_ms":device_ms,"queue_ms":queue_ms,"graph_ms":graph_ms,
            "error":self.error,"device":self.driver.as_ref().map_or(self.choice.as_str(),|d|&d.label),"choice":self.choice,"devices":self.devices,
            "meters":meters,"analysis":self.analysis.value,"inserts":self.taps.devices_json,
            "frames":bus.frames.load(Relaxed),"callbacks":self.callbacks,"buffer":buffer,
            "min_buffer":bus.min_buffer.load(Relaxed),"max_buffer":bus.max_buffer.load(Relaxed),
            "dsp_allocations":self.taps.dsp_allocations,"render_overruns":self.render_overruns,"priority":self.priority,
            "dropouts":totals.iter().sum::<usize>(),"underruns":totals[0],"missed":totals[1],"driver_errors":totals[2],
            "incidents":self.dropouts,"allocations":bus.allocations.load(Relaxed),"peak_us":peak,"callback_us":peak_cb
        })
    }
    fn run(mut self, rx: mpsc::Receiver<Request>, tx: mpsc::SyncSender<Value>) {
        // Prefer the feeder over background compiles and analysis, without
        // changing the entire app's priority or requesting real-time privileges.
        #[cfg(windows)]
        {
            use thread_priority::{
                ThreadPriority, WinAPIThreadPriority, set_current_thread_priority,
            };
            self.priority = set_current_thread_priority(ThreadPriority::Os(
                WinAPIThreadPriority::AboveNormal.into(),
            ))
            .is_ok();
        }
        let mut next = Instant::now();
        loop {
            let wait = if self.finished || self.bus.queue.len() >= self.prime_depth() {
                1
            } else if !self.playing && self.preview.is_none()
                || self.driver.is_none() && self.retry > Instant::now()
            {
                16
            } else {
                0
            };
            let req = if wait == 0 {
                match rx.try_recv() {
                    Ok(v) => Some(v),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(_) => return,
                }
            } else {
                match rx.recv_timeout(Duration::from_millis(wait)) {
                    Ok(v) => Some(v),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(_) => return,
                }
            };
            for event in req.into_iter().chain(rx.try_iter().take(63)) {
                if let Err(err) = self.request(event) {
                    self.error = err
                }
            }
            if let Err(err) = self.produce() {
                self.error = err;
                if self.driver.is_some() {
                    self.playing = false;
                    self.preview = None;
                    self.auditions.cancel();
                    self.locate(self.tick)
                }
            }
            // Serialize diagnostics when enough audio is queued. During
            // overload, keep device recovery responsive on a 100ms bound.
            let now = Instant::now();
            if now >= next
                && (!self.playing
                    || self.bus.queue.len() >= self.prime_depth() / 2
                    || now.duration_since(next) >= Duration::from_millis(100))
            {
                let _ = tx.try_send(self.report());
                next = Instant::now() + Duration::from_millis(32);
            }
        }
    }
}
