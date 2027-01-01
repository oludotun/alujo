//! Fixed-capacity handoff to the telemetry thread. The renderer exchanges
//! counters with a spare tap set and only moves a PCM window once it fills.
//! All formatting, JSON construction, buffer replacement and retention of
//! incident history run here, never on the DSP producer.
use super::*;
use crossbeam_queue::ArrayQueue;

pub struct Bank {
    pub active: meters::Taps,
    spares: Arc<ArrayQueue<meters::Taps>>,
}
impl Bank {
    pub fn new(p: &Project, key: &str) -> Self {
        let spares = Arc::new(ArrayQueue::new(2));
        for _ in 0..2 {
            let _ = spares.push(meters::Taps::new(p, key.into()));
        }
        Self {
            active: meters::Taps::new(p, key.into()),
            spares,
        }
    }
}

struct Snapshot {
    project: Arc<Project>,
    selected: Arc<str>,
    settings: Transport,
    tick: i64,
    playing: bool,
    preview: bool,
    rate: u32,
    latency: usize,
    load: f64,
    priority: bool,
    render_overruns: usize,
    urgent_refills: usize,
    urgent_packets: usize,
    disk_dropouts: usize,
    allocations: u64,
    driver_failures: usize,
    worst: usize,
    error: Arc<str>,
    device: Arc<str>,
    choice: Arc<str>,
    requested_frames: u32,
    active: bool,
    queue_target: usize,
    sustained_reserve: bool,
    devices: Arc<Vec<String>>,
    edits: usize,
    fast: usize,
    transfers: usize,
    swap_us: usize,
    taps: meters::Taps,
    recycle: Arc<ArrayQueue<meters::Taps>>,
}
pub struct Reporter {
    queue: Arc<ArrayQueue<Snapshot>>,
    worker: thread::Thread,
    run: Arc<std::sync::atomic::AtomicBool>,
}
impl Drop for Reporter {
    fn drop(&mut self) {
        self.run.store(false, Release);
        self.worker.unpark();
    }
}
impl Reporter {
    pub fn start(bus: Arc<Bus>, tx: mpsc::SyncSender<Value>) -> Self {
        let queue = Arc::new(ArrayQueue::<Snapshot>::new(2));
        let pending = queue.clone();
        let run = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let running = run.clone();
        let worker = thread::spawn(move || {
            let mut history = History::default();
            let mut analysis = meters::Analysis::new();
            while running.load(Acquire) {
                if let Some(mut s) = pending.pop() {
                    s.taps.publish(&s.project, &s.selected, &mut analysis);
                    let report = history.format(&s, &bus, &analysis);
                    let _ = tx.try_send(report);
                    let _ = s.recycle.push(s.taps);
                } else {
                    thread::park();
                }
            }
        });
        Self {
            queue,
            worker: worker.thread().clone(),
            run,
        }
    }
    pub fn send(&self, f: &mut Feeder) {
        if self.queue.is_full() {
            return;
        }
        let Some(mut spare) = f.taps.spares.pop() else {
            return;
        };
        f.taps.active.drain(&mut spare, &f.selected);
        let graph = f.graph.as_ref();
        let p = graph.map_or(&f.project, |g| g.project());
        let snapshot = Snapshot {
            project: p.clone(),
            selected: f.selected.clone(),
            settings: f.settings.clone(),
            tick: f.tick,
            playing: f.playing,
            preview: f.preview.is_some(),
            rate: f.rate(),
            latency: graph.map_or(0, |g| g.latency),
            load: 100. * f.work.as_secs_f64() * f.rate() as f64 / f.produced.max(1) as f64,
            priority: f.priority,
            render_overruns: f.render_overruns,
            urgent_refills: f.refill.episodes,
            urgent_packets: f.refill.packets,
            disk_dropouts: graph.map_or(0, |g| g.disk_dropouts()),
            allocations: f.taps.active.dsp_allocations,
            driver_failures: f.driver_failures,
            worst: std::mem::take(&mut f.worst),
            error: if f.error.is_empty() {
                graph
                    .and_then(|g| g.warnings.message())
                    .unwrap_or_else(|| f.error.clone())
            } else {
                f.error.clone()
            },
            device: f
                .driver
                .as_ref()
                .map_or_else(|| f.choice.clone(), |out| out.label.clone()),
            choice: f.choice.clone(),
            requested_frames: f.requested_frames,
            active: f.driver.is_some(),
            queue_target: f.prime_depth() * FRAMES,
            sustained_reserve: f.sustained_reserve().is_some(),
            devices: f.devices.clone(),
            edits: f.edits,
            fast: f.fast,
            transfers: f.transfers,
            swap_us: f.swap_us,
            taps: spare,
            recycle: f.taps.spares.clone(),
        };
        f.work = Duration::ZERO;
        f.produced = 0;
        let _ = self.queue.push(snapshot);
        self.worker.unpark();
    }
}
struct History {
    start: Instant,
    previous: [usize; 3],
    incidents: VecDeque<Value>,
    gaps: VecDeque<output::Gap>,
    recent: VecDeque<(Instant, usize, usize)>,
}
impl Default for History {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            previous: [0; 3],
            incidents: Default::default(),
            gaps: VecDeque::with_capacity(12),
            recent: Default::default(),
        }
    }
}
impl History {
    fn format(&mut self, s: &Snapshot, bus: &Bus, analysis: &meters::Analysis) -> Value {
        let now = Instant::now();
        self.recent
            .push_back((now, s.worst, bus.max_time.swap(0, AcqRel) / 1000));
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
            bus.starved.load(Acquire),
            bus.deadlines.load(Relaxed),
            s.driver_failures,
        ];
        for (i, reason) in [
            "Render queue starved",
            "Callback exceeded its deadline",
            "Output disconnected or stalled",
        ]
        .iter()
        .enumerate()
        {
            let count = totals[i].saturating_sub(self.previous[i]);
            if count > 0 {
                let slow = s.taps.worst.back().map(|x| x.2.as_str()).unwrap_or("");
                self.incidents.push_back(json!({"time_s":self.start.elapsed().as_secs_f32(),"reason":reason,"count":count,"device":slow}));
                if self.incidents.len() > 12 {
                    self.incidents.pop_front();
                }
            }
        }
        self.previous = totals;
        while let Some(gap) = bus.gaps.pop() {
            if self.gaps.len() == 12 {
                self.gaps.pop_front();
            }
            self.gaps.push_back(gap);
        }
        let rate = s.rate;
        let buffer = bus.buffer.load(Relaxed);
        let device_ms = if bus.latency.load(Relaxed) > 0 {
            bus.latency.load(Relaxed) as f64 / 1000.
        } else {
            1000. * buffer as f64 / rate as f64
        };
        let queue_ms = 1000. * (bus.queue.len() * FRAMES) as f64 / rate as f64;
        let graph_ms = 1000. * s.latency as f64 / s.project.sample_rate as f64;
        let t = &s.settings;
        let meters = if s.playing {
            &s.taps.levels_json
        } else {
            &Value::Null
        };
        let mut status = json!({
            "tick":s.tick,"playing":s.playing,"preview":s.preview,"loop":t.repeat,"start":t.start,"end":t.end,
            "metronome":t.metro,"count_in":t.beats,"volume":bus.gain(),"load":s.load,"rate":rate,"latency_ms":device_ms+queue_ms+graph_ms,
            "device_ms":device_ms,"queue_ms":queue_ms,"graph_ms":graph_ms,
            "error":&*s.error,"device":&*s.device,"choice":&*s.choice,"devices":&*s.devices,
            "meters":meters,"analysis":analysis.value,"inserts":s.taps.devices_json,
            "frames":bus.frames.load(Relaxed),"callbacks":bus.callbacks.load(Relaxed),"buffer":buffer,
            "min_buffer":bus.min_buffer.load(Relaxed),"max_buffer":bus.max_buffer.load(Relaxed),
            "dsp_allocations":AUDIT.then_some(s.allocations),"disk_dropouts":s.disk_dropouts,"render_overruns":s.render_overruns,"priority":s.priority,
            "dropouts":totals.iter().sum::<usize>(),"underruns":totals[0],"missed":totals[1],"driver_errors":totals[2],
            "incidents":self.incidents,"allocations":AUDIT.then_some(bus.allocations.load(Relaxed)),"peak_us":peak,"callback_us":peak_cb
        });
        let mut extra = json!({
            "urgent_refills":s.urgent_refills,"urgent_packets":s.urgent_packets,
            "requested_frames":s.requested_frames,"driver_open":s.active,"queue_target":s.queue_target,"sustained_reserve":s.sustained_reserve,
            "shared_event_output":bus.shared.load(Acquire),"stream_latency_us":bus.stream_us.load(Relaxed),"recent_gaps":self.gaps,
            "edit_swaps":s.edits,"fast_edits":s.fast,"state_transfers":s.transfers,"edit_us":s.swap_us,
            "applied_revision":bus.applied.load(Acquire),"max_silence":AUDIT.then_some(bus.silence.load(Relaxed)),
            "edit_callback_us":AUDIT.then_some(bus.edit_callback_us.load(Relaxed)),
            "estimated_output_us":AUDIT.then_some(bus.estimated_output_us.load(Relaxed)).filter(|n|*n!=0),
            "gap_frames":bus.gap_frames.load(Relaxed),"generation":bus.generation.load(Acquire)
        });
        if s.playing && !s.preview {
            status["callback_anchor"] = json!(bus.anchor());
            if t.repeat
                && let Ok(map) = s.project.tempo_map()
            {
                status["cycle"] = json!(
                    t.bounds(&s.project)
                        .map(|tick| map.frame_at(alujo_time::Tick(tick)).0)
                );
            }
        }
        status
            .as_object_mut()
            .unwrap()
            .append(extra.as_object_mut().unwrap());
        status
    }
}
