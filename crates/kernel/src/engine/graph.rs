//! Acyclic render plan. Each live slot holds one pre/post window. Staging
//! slots are shared across levels. Neither grows with the length of the song.
use super::{dsp::*, events, fx, *};
use crate::BLOCK;
use alujo_dsp::{environment::AudioFp, math::wide::clamp};
use alujo_time::Tick;
use rayon::prelude::*;
use std::{collections::BTreeSet, sync::OnceLock};
const WINDOW: usize = 64;
pub(super) use alujo_devices::control::{self, Curve, lanes};
mod live;
mod mix;
pub use mix::ExportRouting;
mod workers;
use control::TempoClock;
pub use live::{Live, Monitor};

// A failed callback must not allocate diagnostics on the audio thread.
#[derive(Debug, Copy, Clone)]
struct Fault {
    slot: usize,
    frame: usize,
}
impl From<Fault> for Error {
    fn from(f: Fault) -> Self {
        Error::new(
            "E_RANGE",
            "graph",
            format!("Non-finite output in slot {} at frame {}", f.slot, f.frame),
        )
    }
}
type BlockResult = std::result::Result<(), Fault>;

type Block = [Stereo; BLOCK];
#[derive(Clone)]
enum Route {
    Main,
    Send(String),
    Side(String),
}
#[derive(Clone)]
struct Edge {
    from: String,
    kind: Route,
}
struct Input {
    from_pair: usize,
    to_pair: usize,
    before_fx: bool,
    slot: usize,
    pre: bool,
    delay: Delay,
    gain: f64,
}
/// A worker processor for playback or printing a freeze. Never invoked from
/// deterministic export or the hardware callback.
pub trait ExternalInsert: std::marker::Send + Sync {
    fn notes(&mut self, _notes: &[PluginNote]) {}
    fn process(&mut self, first: i64, samples: &mut [Stereo]) -> bool;
}
struct External {
    processor: Option<Box<dyn ExternalInsert>>,
    samples: Vec<Stereo>,
    missing: Delay,
    used: usize,
}
impl External {
    fn exchange(&mut self, first: i64, frames: &mut Block) -> bool {
        // Two native blocks form a desktop period. The preceding period
        // is returned in order, with its delay included in the graph.
        frames.swap_with_slice(&mut self.samples[self.used..self.used + BLOCK]);
        self.used += BLOCK;
        if self.used == self.samples.len() {
            if let Some(processor) = &mut self.processor {
                if !processor.process(first + BLOCK as i64 - self.used as i64, &mut self.samples) {
                    return false;
                }
            } else if !self.missing.is_empty() {
                for x in &mut self.samples {
                    *x = self.missing.process(*x)
                }
            }
            self.used = 0;
        }
        true
    }
}
struct Insert {
    parallel_delay: Vec<Delay>,
    frozen: Option<Vec<Stereo>>,
    capture: Option<Vec<Stereo>>,
    output_delay: usize,
    external: Option<Box<External>>,
    id: String,
    side: Option<Input>,
    fx: fx::Fx,
    automation: Vec<Curve>,
    device: Device,
    time_offset: usize,
    bpm: f64,
    clock: Option<TempoClock>,
    next: usize,
    moving: bool,
}
impl Insert {
    fn control(&mut self, time: usize) -> bool {
        let mut changed = false;
        if let Some(clock) = &self.clock {
            let bpm = clock.bpm(time);
            changed = self.bpm != bpm;
            self.bpm = bpm;
        }
        for lane in &self.automation {
            let value = lane.value(time);
            let current = self.device.params.get_mut(&lane.key).unwrap();
            changed |= *current != value;
            *current = value;
        }
        changed
    }
    fn process(
        &mut self,
        frame: usize,
        x: Stereo,
        buffers: &[Vec<Scratch>],
        index: usize,
    ) -> Stereo {
        let side = if let Some(input) = &mut self.side {
            input
                .delay
                .process(buffers[input.slot][index / BLOCK].post[index % BLOCK])
        } else {
            x
        };
        let time = frame.saturating_sub(self.time_offset);
        if (!self.automation.is_empty() || self.clock.is_some()) && frame >= self.time_offset {
            if time >= self.next {
                if self.next == 0 && time > 0 {
                    self.control(time);
                    self.fx.configure(&self.device, self.bpm)
                }
                self.next = control::horizon(&self.automation, time);
                if let Some(clock) = &self.clock {
                    self.next = clock.horizon(time, self.next)
                }
                self.moving = self.control(self.next);
                if self.moving {
                    self.fx.target(&self.device, self.bpm)
                }
            }
            // Current coefficients are consumed first. Reach the next
            // control point exactly before its own sample is evaluated.
            if self.moving {
                let out = self.fx.process(x, side, frame);
                self.fx.approach(self.next - time);
                return out;
            }
        }
        self.fx.process(x, side, frame)
    }
}

#[derive(Default)]
struct Override {
    level: bool,
    pan: bool,
    pan_right: bool,
}
struct Node {
    pairs: usize,
    backend: alujo_dsp::simd::Backend,
    id: String,
    slot: usize,
    input_delay: usize,
    output_delay: usize,
    origin: usize,
    write_start: usize,
    inputs: Vec<Input>,
    source: events::Source,
    has_source: bool,
    chain: Vec<Insert>,
    gain: mix::Matrix,
    mode: mix::Pan,
    held: Override,
    pan_right: f64,
    heard: bool,
    mute: bool,
    solo: (bool, bool),
    mute_gain: f64,
    mute_left: usize,
    smooth: usize,
    next: usize,
    target: mix::Matrix,
    automation: Vec<Curve>,
    pan: f64,
    level: f64,
    dry: Vec<Stereo>,
    output: Vec<Stereo>,
}
#[derive(Clone)]
struct Scratch {
    dry: Block,
    aux: Vec<[Block; 2]>,
    pre: Block,
    post: Block,
}
impl Default for Scratch {
    fn default() -> Self {
        Self {
            dry: [[0.; 2]; BLOCK],
            aux: vec![],
            pre: [[0.; 2]; BLOCK],
            post: [[0.; 2]; BLOCK],
        }
    }
}
impl Node {
    fn automated_matrix(&self, time: usize) -> mix::Matrix {
        let (mut level, mut pan, mut right) = (self.level, self.pan, self.pan_right);
        for lane in &self.automation {
            match lane.key.as_str() {
                "pan" if !self.held.pan => pan = lane.value(time),
                "pan_right" if !self.held.pan_right => right = lane.value(time),
                "gain_db" if !self.held.level => level = clamp(lane.value(time), -144., 48.),
                _ => (),
            }
        }
        self.mode.matrix(pan, right, db(level))
    }
    fn gesture(&mut self, param: &str, value: f64, active: bool, ramp: usize) {
        match param {
            "gain_db" => {
                self.level = clamp(value, -144., 48.);
                self.held.level = active;
            }
            "pan" => {
                self.pan = clamp(value, -1., 1.);
                self.held.pan = active;
            }
            "pan_right" => {
                self.pan_right = clamp(value, -1., 1.);
                self.held.pan_right = active;
            }
            _ => return,
        }
        self.next = 0;
        self.target = self.mode.matrix(self.pan, self.pan_right, db(self.level));
        self.smooth = if self.automation.is_empty() { ramp } else { 0 };
        if self.smooth == 0 {
            self.gain = self.target;
        }
    }
    fn process(
        &mut self,
        offset: usize,
        rate: f64,
        buffers: &[Vec<Scratch>],
        staging: &mut [Scratch],
        meter: &mut impl Monitor,
    ) -> BlockResult {
        let fp = AudioFp::enter();
        for (block, temp) in staging.iter_mut().enumerate() {
            fp.check();
            meter.begin(&self.id);
            // Sum contiguous blocks one edge at a time. This keeps each
            // sample's source-first, sorted f64 reduction unchanged.
            let start = offset + block * BLOCK;
            let mut sum = [[0.; 2]; BLOCK];
            if self.has_source {
                for (j, pair) in sum.iter_mut().enumerate() {
                    if start + j >= self.origin + self.input_delay {
                        *pair = self.source.tick(start + j - self.input_delay, rate);
                    }
                }
            }
            meter.source(&self.id);
            for pair in &mut temp.aux[..self.pairs - 1] {
                pair[0].fill([0.; 2])
            }
            for input in &mut self.inputs {
                let slot = &buffers[input.slot][block];
                let src = if input.before_fx {
                    &slot.dry
                } else if input.from_pair > 0 {
                    &slot.aux[input.from_pair - 1][usize::from(!input.pre)]
                } else if input.pre {
                    &slot.pre
                } else {
                    &slot.post
                };
                if input.to_pair != 0 {
                    let dst = &mut temp.aux[input.to_pair - 1][0];
                    for (out, x) in dst.iter_mut().zip(src) {
                        let v = input.delay.process(*x);
                        for c in 0..2 {
                            out[c] += (v[c] as f64 * input.gain) as f32
                        }
                    }
                    continue;
                }
                if input.delay.is_empty() {
                    self.backend.accumulate_stereo(&mut sum, src, input.gain);
                } else {
                    for (pair, sample) in sum.iter_mut().zip(src) {
                        let aligned = input.delay.process(*sample);
                        for i in 0..2 {
                            pair[i] += aligned[i] as f64 * input.gain;
                        }
                    }
                }
            }
            for (j, mix) in sum.into_iter().enumerate() {
                let frame = start + j;
                let x = mix.map(|v| v as f32);
                if let Some(i) = frame.checked_sub(self.write_start + self.input_delay)
                    && let Some(dst) = self.dry.get_mut(i)
                {
                    *dst = x;
                }
                temp.pre[j] = x;
            }
            temp.dry = temp.pre;
            for insert in &mut self.chain {
                let (source, destination, ms) =
                    insert.device.pins.as_ref().map_or((0, 0, false), |p| {
                        (p.input as usize, p.output as usize, p.mid_side)
                    });
                let routed = self.pairs > 1 || ms;
                let mut original = if routed { temp.pre } else { [[0.; 2]; BLOCK] };
                if source != 0 {
                    temp.pre = temp.aux[source - 1][0]
                }
                if ms {
                    for x in &mut temp.pre {
                        *x = [(x[0] + x[1]) * 0.5, (x[0] - x[1]) * 0.5]
                    }
                }
                meter.begin(&insert.id);
                if let Some(frozen) = &insert.frozen {
                    for (j, x) in temp.pre.iter_mut().enumerate() {
                        *x = (start + j)
                            .checked_sub(insert.output_delay)
                            .and_then(|t| frozen.get(t))
                            .copied()
                            .unwrap_or_default();
                    }
                } else if let Some(external) = &mut insert.external {
                    if !external.exchange(start as i64 - insert.time_offset as i64, &mut temp.pre) {
                        return Err(Fault {
                            slot: self.slot,
                            frame: start,
                        });
                    }
                } else {
                    for (j, x) in temp.pre.iter_mut().enumerate() {
                        *x = insert.process(start + j, *x, buffers, block * BLOCK + j);
                    }
                }
                if let Some(capture) = &mut insert.capture {
                    for (j, x) in temp.pre.iter().enumerate() {
                        if let Some(i) = (start + j).checked_sub(insert.output_delay)
                            && let Some(dst) = capture.get_mut(i)
                        {
                            *dst = *x
                        }
                    }
                }
                if ms {
                    for x in &mut temp.pre {
                        *x = [x[0] + x[1], x[0] - x[1]]
                    }
                }
                if destination != 0 {
                    temp.aux[destination - 1][0] = temp.pre;
                    std::mem::swap(&mut temp.pre, &mut original);
                }
                if !insert.parallel_delay.is_empty() {
                    for (index, delay) in insert.parallel_delay.iter_mut().enumerate() {
                        if index == destination {
                            continue;
                        }
                        let block = if index == 0 {
                            &mut temp.pre
                        } else {
                            &mut temp.aux[index - 1][0]
                        };
                        for x in block {
                            *x = delay.process(*x)
                        }
                    }
                }
                meter.insert(&insert.id);
            }
            for j in 0..BLOCK {
                let frame = start + j;
                let mut x = temp.pre[j];
                if self.mute_left > 0 {
                    self.mute_gain = blend(
                        self.mute_gain,
                        if self.mute { 0. } else { 1. },
                        1. / self.mute_left as f64,
                    );
                    self.mute_left -= 1;
                }
                if self.mute_gain != 1. {
                    x = x.map(|v| v * self.mute_gain as f32);
                    // The dry export was captured separately. A pre-FX send
                    // still follows strip mute, like the other send taps.
                    temp.dry[j] = temp.dry[j].map(|v| v * self.mute_gain as f32);
                }
                temp.pre[j] = x;
                let time = frame.saturating_sub(self.output_delay);
                if !self.automation.is_empty() && time >= self.next {
                    self.gain = if self.next == 0 {
                        self.automated_matrix(time)
                    } else {
                        self.target
                    };
                    self.next = control::horizon(&self.automation, time);
                    self.target = self.automated_matrix(self.next)
                }
                if self.smooth > 0 {
                    self.gain = self.gain.interpolate(self.target, 1. / self.smooth as f64);
                    self.smooth -= 1;
                }
                for pair in &mut temp.aux[..self.pairs - 1] {
                    pair[0][j] = pair[0][j].map(|v| v * self.mute_gain as f32);
                    pair[1][j] = self.gain.process(pair[0][j]);
                    if !pair[1][j].iter().all(|v| v.is_finite()) {
                        return Err(Fault {
                            slot: self.slot,
                            frame: time,
                        });
                    }
                }
                let out = self.gain.process(x);
                if !self.automation.is_empty() && frame >= self.output_delay {
                    self.gain = self
                        .gain
                        .interpolate(self.target, 1. / (self.next - time) as f64)
                }
                if !out.iter().all(|v| v.is_finite()) {
                    return Err(Fault {
                        slot: self.slot,
                        frame: time,
                    });
                }
                temp.post[j] = out;
                if frame >= self.write_start + self.output_delay
                    && let Some(dst) = self.output.get_mut(time - self.write_start)
                {
                    *dst = if self.heard { out } else { [0.; 2] };
                }
            }
            meter.end(
                &self.id,
                start,
                self.output_delay,
                if self.heard {
                    &temp.post
                } else {
                    &[[0.; 2]; BLOCK]
                },
            );
        }
        Ok(())
    }
}

pub struct Graph {
    disk: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    nodes: Vec<workers::Task>,
    by_track: Map<usize>,
    by_device: Map<(usize, usize)>,
    scratch: Vec<Vec<Scratch>>,
    staging: Vec<Vec<Scratch>>,
    levels: Vec<std::ops::Range<usize>>,
    frames: usize,
    rate: u32,
    offset: usize,
}
fn routes(p: &Project) -> Map<Vec<Edge>> {
    let mut map: Map<Vec<Edge>> = p.tracks.keys().map(|k| (k.clone(), vec![])).collect();
    map.insert("master".into(), vec![]);
    for (id, t) in &p.tracks {
        map.get_mut(&t.output).unwrap().push(Edge {
            from: id.clone(),
            kind: Route::Main,
        });
    }
    for (key, s) in &p.sends {
        map.get_mut(&s.to).unwrap().push(Edge {
            from: s.from.clone(),
            kind: Route::Send(key.clone()),
        });
    }
    for (key, edges) in &mut map {
        let ids = p.tracks.get(key).map_or(&p.master, |t| &t.chain);
        for id in ids {
            let d = &p.devices[id];
            if !d.bypass
                && let Some(src) = &d.sidechain
            {
                edges.push(Edge {
                    from: src.clone(),
                    kind: Route::Side(id.clone()),
                });
            }
        }
        edges.sort_by(|a, b| a.from.cmp(&b.from));
    }
    map
}
struct Order {
    nodes: Vec<String>,
    levels: Vec<std::ops::Range<usize>>,
}
fn ordering(routes: &Map<Vec<Edge>>) -> Result<Order> {
    let mut pending: BTreeSet<_> = routes.keys().collect();
    let mut nodes = Vec::new();
    let mut levels = Vec::new();
    while !pending.is_empty() {
        let ready: Vec<_> = pending
            .iter()
            .copied()
            .filter(|id| routes[*id].iter().all(|e| !pending.contains(&e.from)))
            .collect();
        if ready.is_empty() {
            return Err(Error::new("E_CYCLE", "routing", "Unresolved dependencies"));
        }
        let start = nodes.len();
        for id in ready {
            nodes.push(id.clone());
            pending.remove(id);
        }
        levels.push(start..nodes.len());
    }
    Ok(Order { nodes, levels })
}
/// Preserve the position within the bar across meter changes when possible.
/// Each meter change begins a bar. A shorter destination bar clips the offset.
fn preroll_tick(p: &Project, at: i64) -> i64 {
    let start_of_bar = |tick| {
        let meter = &p.meter[p.meter.partition_point(|m| m.at <= tick) - 1];
        tick - (tick - meter.at) % p.bar_ticks(tick)
    };
    let mut start = start_of_bar(at);
    let offset = at - start;
    let mut previous_length = 0;
    for _ in 0..4 {
        if start == 0 {
            return 0;
        }
        let previous = start_of_bar(start - 1);
        previous_length = start - previous;
        start = previous;
    }
    start + offset.min(previous_length - 1)
}

/// Repeated renders on the same worker count share a bounded pool. The
/// default reserves a fixed machine-dependent width, including for stems.
fn offline_pool(workers: usize) -> Result<&'static rayon::ThreadPool> {
    static POOLS: [OnceLock<std::result::Result<rayon::ThreadPool, String>>; 24] =
        [const { OnceLock::new() }; 24];
    POOLS[workers - 1]
        .get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(workers)
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| Error::new("E_BUSY", "workers", e))
}

#[derive(Default)]
struct CompileMode<'a> {
    live: bool,
    direct: Option<usize>,
    printing: bool,
    selection: Option<&'a ExportRouting<'a>>,
}
impl Graph {
    pub fn compile(p: &Project, root: &Path, stems: bool) -> Result<Self> {
        Self::compile_window(p, root, stems, None)
    }
    /// All clocks retain absolute project time, including in the warm-up
    /// region. Allocate result storage only for the requested output interval.
    pub(super) fn compile_window(
        p: &Project,
        root: &Path,
        stems: bool,
        quick: Option<[i64; 2]>,
    ) -> Result<Self> {
        Self::compile_mode(p, root, stems, quick, false, None, false)
    }
    fn compile_mode(
        p: &Project,
        root: &Path,
        stems: bool,
        quick: Option<[i64; 2]>,
        live: bool,
        direct: Option<usize>,
        printing: bool,
    ) -> Result<Self> {
        Self::compile_routed(
            p,
            root,
            stems,
            quick,
            CompileMode {
                live,
                direct,
                printing,
                selection: None,
            },
        )
    }
    fn compile_routed(
        p: &Project,
        root: &Path,
        stems: bool,
        quick: Option<[i64; 2]>,
        mode: CompileMode<'_>,
    ) -> Result<Self> {
        let CompileMode {
            live,
            direct,
            printing,
            selection,
        } = mode;
        let _fp = AudioFp::enter();
        p.validate()?;
        let freeze_key = p
            .devices
            .values()
            .any(|d| d.frozen.is_some())
            .then(|| p.freeze_key());
        let mut freeze_budget = 125_000_000usize;
        let rate = p.sample_rate as f64;
        let map = p.tempo_map()?;
        let [lo, hi] = quick.unwrap_or([0, p.end_tick()]);
        if lo < 0 || lo >= hi || hi > p.end_tick() {
            return Err(Error::new(
                "E_RANGE",
                "range",
                "Require 0 <= start < end <= project end",
            ));
        }
        let frame = |tick| map.frame_at(Tick(tick)).0 as usize;
        let origin =
            direct.map_or_else(|| frame(preroll_tick(p, lo)), |start| start / BLOCK * BLOCK);
        let write_start = direct.unwrap_or_else(|| frame(lo));
        let end = frame(hi);
        let frames = end.saturating_sub(write_start);
        let copies = if stems {
            1 + 2 * selection.map_or(p.tracks.len(), ExportRouting::stem_count)
        } else {
            1
        };
        if frames == 0 || end - origin > 500_000_000 || frames.saturating_mul(copies) > 500_000_000
        {
            return Err(Error::new(
                "E_RANGE",
                "length",
                "Empty project or offline output exceeds 4 GB. Split the render.",
            ));
        }
        // Budget effect memory separately from the output and imported PCM.
        // An input DAG can fan a long lookahead chain into many delay lines.
        let mut delay_budget = 32_000_000usize;
        let mut reserve = |size: usize| -> Result<()> {
            delay_budget = delay_budget.checked_sub(size).ok_or_else(|| {
                Error::new(
                    "E_RANGE",
                    "routing",
                    "Delay storage exceeds 32 million stereo frames",
                )
            })?;
            Ok(())
        };
        for d in p.devices.values().filter(|d| !d.bypass) {
            reserve(match d.kind.as_str() {
                "delay" => p.sample_rate as usize * 4 + 2,
                "reverb" => p.sample_rate as usize * 5,
                _ => fx::latency(d, rate),
            })?;
        }
        let mut sample_budget = 125_000_000usize;
        for (key, a) in &p.assets {
            let used = if events::streamable(p, key)
                && (p.contents.values().any(|d| d.asset.as_ref() == Some(key))
                    || p.devices
                        .values()
                        .any(|d| d.regions.iter().any(|r| r.asset == *key)))
            {
                p.sample_rate as usize * 2
            } else {
                a.frames
            };
            sample_budget = sample_budget.checked_sub(used).ok_or_else(|| {
                Error::new(
                    "E_RANGE",
                    key,
                    "Stored PCM exceeds the 125 million frame sample budget",
                )
            })?;
        }
        let clock = TempoClock::new(p, &map);
        let mut bank = stream::Bank::new(live);
        bank.warp_budget = sample_budget;
        let disk = bank.misses.clone();
        let mut sources = events::compile(p, &map, root, &clock, &mut bank, origin, selection)?;
        bank.start()?;
        let listen = mix::Listen::new(p);
        let routes = routes(p);
        let Order {
            nodes: order,
            levels,
        } = ordering(&routes)?;
        let mut last_use: Map<usize> = Map::new();
        for (i, id) in order.iter().enumerate() {
            for edge in &routes[id] {
                last_use.insert(edge.from.clone(), i);
            }
        }
        let allocate = || -> Result<Vec<Stereo>> {
            let mut data = Vec::new();
            data.try_reserve_exact(frames).map_err(|_| {
                Error::new(
                    "E_RANGE",
                    "length",
                    "Insufficient memory for offline output",
                )
            })?;
            data.resize(frames, [0.; 2]);
            Ok(data)
        };
        let mut occupied = Vec::new();
        let mut dry_delays = Map::new();
        let mut locations: Map<(usize, usize)> = Map::new();
        let backend = alujo_dsp::simd::Backend::native();
        let mut nodes = vec![];
        let mut changed = BTreeSet::new();
        if let Some(path) = selection.filter(|_| freeze_key.is_some()) {
            let active: BTreeSet<_> = p
                .clips
                .values()
                .filter(|c| !c.mute)
                .map(|c| &c.track)
                .collect();
            for track in active {
                if !path.source(track, track) {
                    changed.insert(track.clone());
                }
                for d in p.tracks[track]
                    .chain
                    .iter()
                    .map(|k| &p.devices[k])
                    .filter(|d| !d.bypass)
                {
                    for dest in d.regions.iter().filter_map(|r| r.bus.as_ref()) {
                        if !path.source(track, dest) {
                            changed.insert(dest.clone());
                        }
                    }
                }
            }
        }
        for (i, id) in order.into_iter().enumerate() {
            let slot = occupied
                .iter()
                .position(|&end| end < i)
                .unwrap_or(occupied.len());
            if slot == occupied.len() {
                occupied.push(i);
            }
            occupied[slot] = last_use.get(&id).copied().unwrap_or(i);
            let deps = &routes[&id];
            let input_delay = deps.iter().map(|x| locations[&x.from].1).max().unwrap_or(0);
            let mut inputs = vec![];
            let mut sides = Map::new();
            for edge in deps {
                if !listen.carries(&id, edge) {
                    continue;
                }
                // A frozen prefix is valid only while its original input
                // paths are intact. Propagate cuts through the ordered graph.
                let cut = selection.is_some_and(|path| !path.carries(&id, edge));
                // All output taps, including pre-FX sends and detectors,
                // already carry silence from a muted upstream strip.
                if freeze_key.is_some()
                    && !p.tracks[&edge.from].mute
                    && (cut || changed.contains(&edge.from))
                {
                    changed.insert(id.clone());
                }
                if cut {
                    continue;
                }
                let (slot, mut time) = locations[&edge.from];
                let (mut from_pair, mut to_pair, mut before_fx) = (0, 0, false);
                let (gain, pre) = match &edge.kind {
                    Route::Main => (1., false),
                    Route::Send(key) => {
                        let s = &p.sends[key];
                        from_pair = s.source_pair as usize;
                        to_pair = s.target_pair as usize;
                        before_fx = s.before_fx;
                        if before_fx {
                            time = dry_delays[&edge.from]
                        }
                        (db(s.gain_db), s.pre)
                    }
                    Route::Side(key) => {
                        sides.insert(key.clone(), (slot, time));
                        continue;
                    }
                };
                reserve(input_delay - time)?;
                inputs.push(Input {
                    from_pair,
                    to_pair,
                    before_fx,
                    slot,
                    pre,
                    gain,
                    delay: Delay::new(input_delay - time),
                });
            }
            let track = p.tracks.get(&id);
            let ids = track.map_or(&p.master, |t| &t.chain);
            let pairs = track.map_or(1, |t| t.channels as usize / 2);
            let mut chain = Vec::new();
            let mut output_delay = input_delay;
            let freeze_key = freeze_key.as_ref().filter(|_| !changed.contains(&id));
            let last = ids.iter().rposition(|id| {
                let d = &p.devices[id];
                !d.bypass
                    && d.frozen
                        .as_ref()
                        .is_some_and(|f| Some(&f.key) == freeze_key)
            });
            for (pos, key) in ids.iter().enumerate().skip(if pairs == 1 {
                last.unwrap_or_default()
            } else {
                0
            }) {
                let d = &p.devices[key];
                if d.bypass || matches!(d.kind.as_str(), "synth" | "sampler" | "drums") {
                    continue;
                }
                if let Some(&(_, time)) = sides.get(key) {
                    reserve(output_delay - time)?;
                }
                let side = sides.get(key).map(|&(slot, time)| Input {
                    from_pair: 0,
                    to_pair: 0,
                    before_fx: false,
                    slot,
                    pre: false,
                    gain: 1.,
                    delay: Delay::new(output_delay - time),
                });
                let automation = lanes(p, &map, key);
                let mut device = d.clone();
                for lane in &automation {
                    device.params.insert(lane.key.clone(), lane.value(0));
                }
                let bpm = p.tempo[0].bpm.as_bpm();
                let mut fx = fx::Fx::new(d, rate, bpm);
                if !automation.is_empty() {
                    fx.configure(&device, bpm);
                }
                let synced = clock.dynamic()
                    && device.kind == "delay"
                    && device.params.contains_key("beats");
                if synced || !automation.is_empty() {
                    fx.enable_automation()
                }
                let frozen = if Some(pos) == last
                    || (pairs > 1
                        && d.frozen
                            .as_ref()
                            .is_some_and(|f| Some(&f.key) == freeze_key))
                {
                    let f = d.frozen.as_ref().unwrap();
                    let length = frame(p.end_tick());
                    freeze_budget = freeze_budget.checked_sub(length).ok_or_else(|| {
                        Error::new("E_RANGE", key, "Freeze storage budget exceeded")
                    })?;
                    Some(read_freeze(root, &f.pcm, length)?)
                } else {
                    None
                };
                if !live && !printing && d.plugin.is_some() && frozen.is_none() {
                    return Err(Error::new(
                        "E_IN_USE",
                        key,
                        "Freeze the active or outdated plugin before deterministic rendering",
                    ));
                }
                let period = if printing { 512 } else { fx::EXTERNAL_FRAMES };
                let delay = if frozen.is_some() {
                    0
                } else if d.plugin.is_some() && printing {
                    period + d.latency as usize
                } else {
                    fx::latency(d, rate)
                };
                let parallel_delay = if pairs > 1 && delay > 0 {
                    reserve(pairs * delay)?;
                    (0..pairs).map(|_| Delay::new(delay)).collect()
                } else {
                    vec![]
                };
                chain.push(Insert {
                    parallel_delay,
                    output_delay: output_delay + delay,
                    capture: None,
                    external: d.plugin.as_ref().filter(|_| frozen.is_none()).map(|_| {
                        Box::new(External {
                            processor: None,
                            samples: vec![[0.; 2]; period],
                            missing: Delay::new(delay - period),
                            used: 0,
                        })
                    }),
                    frozen,
                    clock: synced.then(|| clock.clone()),
                    next: 0,
                    moving: false,
                    id: key.clone(),
                    fx,
                    device,
                    side,
                    bpm,
                    automation,
                    time_offset: output_delay,
                });
                output_delay += delay;
            }
            dry_delays.insert(id.clone(), input_delay);
            locations.insert(id.clone(), (slot, output_delay));
            let pan = track.map_or(0., |t| t.pan);
            let level = track.map_or(0., |t| t.gain_db);
            let mode = mix::Pan::new(p, track);
            let pan_right = track.map_or(1., |t| t.pan_right);
            let gain = mode.matrix(pan, pan_right, db(level));
            let has_source = sources.contains_key(&id);
            let mut source = sources.remove(&id).unwrap_or_default();
            if origin > 0 {
                source.chase(origin, rate);
            }
            let mute = track.is_some_and(|t| t.mute);
            let heard = selection.map_or_else(|| listen.heard(&id), |path| path.heard(&id));
            let automation = lanes(p, &map, &id);
            // Hidden inputs can feed a detector or return but must never
            // acquire deliverable buffers, including the pre-mute dry tap.
            let capture =
                stems && track.is_some() && selection.is_none_or(|path| path.requested(&id));
            let dry = if capture { allocate()? } else { vec![] };
            let output = if !live && (capture || track.is_none()) {
                allocate()?
            } else {
                vec![]
            };
            nodes.push(Node {
                pairs,
                backend,
                id,
                slot,
                input_delay,
                output_delay,
                origin,
                write_start,
                inputs,
                source,
                has_source,
                chain,
                gain,
                mute,
                solo: track.map_or((false, false), |t| (t.solo, t.solo_safe)),
                mute_gain: if mute { 0. } else { 1. },
                mute_left: 0,
                smooth: 0,
                next: 0,
                target: gain,
                automation,
                pan,
                level,
                mode,
                held: Override::default(),
                pan_right,
                heard,
                dry,
                output,
            });
        }
        let width = levels.iter().map(|l| l.len()).max().unwrap_or(1);
        let extra = nodes.iter().map(|n| n.pairs).max().unwrap_or(1) - 1;
        let windows = if live { 1 } else { WINDOW };
        if extra * (occupied.len() + width) * windows * BLOCK * 2 > 32_000_000 {
            return Err(Error::new(
                "E_RANGE",
                "routing",
                "Pin matrix memory budget exceeded",
            ));
        }
        let slots = |size| {
            (0..size)
                .map(|_| {
                    vec![
                        Scratch {
                            aux: vec![[[[0.; 2]; BLOCK]; 2]; extra],
                            ..Scratch::default()
                        };
                        windows
                    ]
                })
                .collect()
        };
        Ok(Self {
            disk,
            by_track: nodes
                .iter()
                .enumerate()
                .map(|(i, n)| (n.id.clone(), i))
                .collect(),
            by_device: nodes
                .iter()
                .enumerate()
                .flat_map(|(i, n)| {
                    n.chain
                        .iter()
                        .enumerate()
                        .map(move |(j, d)| (d.id.clone(), (i, j)))
                })
                .collect(),
            nodes: nodes.into_iter().map(workers::Task::new).collect(),
            scratch: slots(occupied.len()),
            staging: slots(width),
            levels,
            frames: end,
            rate: p.sample_rate,
            offset: origin,
        })
    }

    pub fn latency(&self) -> usize {
        self.nodes.last().map_or(0, |n| n.output_delay)
    }
    pub fn buffer_count(&self) -> usize {
        self.scratch.len()
    }

    /// Preserve compatible device state between identically positioned plans.
    /// Sources in a replacement plan must first be chased to that position.
    pub fn transfer_state(&mut self, old: &mut Self) -> usize {
        if old.offset != self.offset || old.rate != self.rate {
            return 0;
        }
        let mut moved = 0;
        for n in &mut self.nodes {
            if let Some(prev) = old.by_track.get(&n.id).map(|&index| &old.nodes[index])
                && prev.input_delay == n.input_delay
            {
                n.source.retain_state(&prev.source);
                if prev.inputs.len() == n.inputs.len() {
                    for (a, b) in n.inputs.iter_mut().zip(&prev.inputs) {
                        if a.slot == b.slot
                            && a.pre == b.pre
                            && a.before_fx == b.before_fx
                            && a.from_pair == b.from_pair
                            && a.to_pair == b.to_pair
                        {
                            a.delay.copy_state(&b.delay)
                        }
                    }
                }
            }
            for i in &mut n.chain {
                if let Some(prev) = old
                    .by_device
                    .get(&i.id)
                    .map(|&(node, insert)| &old.nodes[node].chain[insert])
                    && prev.device.kind == i.device.kind
                    && prev.time_offset == i.time_offset
                {
                    i.fx.copy_state(&prev.fx);
                    if let (Some(a), Some(b)) = (&mut i.side, &prev.side)
                        && a.slot == b.slot
                    {
                        a.delay.copy_state(&b.delay)
                    }
                    moved += 1;
                }
            }
        }
        moved
    }

    fn run_window(&mut self, blocks: usize, parallel: bool) -> BlockResult {
        let offset = self.offset;
        let rate = self.rate as f64;
        for range in &self.levels {
            let nodes = &mut self.nodes[range.clone()];
            let staging = &mut self.staging[..nodes.len()];
            let buffers = &self.scratch;
            let process = |(node, stage): (&mut workers::Task, &mut Vec<Scratch>)| {
                node.process(offset, rate, buffers, &mut stage[..blocks], &mut ())
            };
            if parallel && nodes.len() > 1 {
                nodes
                    .par_iter_mut()
                    .zip(staging.par_iter_mut())
                    .try_for_each(process)?;
            } else {
                nodes
                    .iter_mut()
                    .zip(staging.iter_mut())
                    .try_for_each(process)?;
            }
            // Until every sibling has finished, all its inputs must stay live.
            // Commit in the same order as the compiler's slot allocator.
            for (node, stage) in nodes.iter().zip(staging) {
                std::mem::swap(&mut self.scratch[node.slot], stage);
            }
        }
        self.offset += BLOCK * blocks;
        Ok(())
    }
    /// Print aligned, full-precision audio from selected insert outputs in one pass.
    /// A failed bind or process aborts the entire print before any asset is committed.
    pub fn print(
        p: &Project,
        root: &Path,
        ids: &BTreeSet<String>,
        mut bind: impl FnMut(&str, &Device) -> Result<Box<dyn ExternalInsert>>,
    ) -> Result<Map<Vec<Stereo>>> {
        let mut graph = Self::compile_mode(p, root, false, None, false, None, true)?;
        if graph.frames.saturating_mul(ids.len()) > 125_000_000 {
            return Err(Error::new("E_RANGE", "freeze", "Freeze budget exceeded"));
        }
        // Trace the requested taps backwards. Printing a track must not
        // start unrelated processors, including those after the tap and
        // effects on a source that only contributes a pre-FX send.
        let edges = routes(p);
        let listen = mix::Listen::new(p);
        let mut demand = Map::<usize>::new();
        let mut needs_dry = BTreeSet::new();
        for n in graph.nodes.iter().rev() {
            let tap = n
                .chain
                .iter()
                .rposition(|i| ids.contains(&i.id))
                .map(|i| i + 1);
            let Some(count) = tap.max(demand.get(&n.id).copied()) else {
                continue;
            };
            demand.insert(n.id.clone(), count);
            let prefix = &n.chain[..count.min(n.chain.len())];
            // A stereo freeze replaces its main input, but downstream
            // detectors still need their sidechains. A simultaneous dry
            // send also needs the original signal feeding the strip.
            let replaced = n.pairs == 1
                && prefix.iter().any(|i| i.frozen.is_some())
                && !needs_dry.contains(&n.id);
            for edge in &edges[&n.id] {
                if (replaced && !matches!(edge.kind, Route::Side(_)))
                    || !listen.carries(&n.id, edge)
                {
                    continue;
                }
                let extent = match &edge.kind {
                    Route::Side(id)
                        if !prefix.iter().any(|i| i.id == *id && i.frozen.is_none()) =>
                    {
                        continue;
                    }
                    Route::Send(id) if p.sends[id].before_fx => {
                        needs_dry.insert(edge.from.clone());
                        0
                    }
                    _ => usize::MAX,
                };
                let needed = demand.entry(edge.from.clone()).or_default();
                *needed = (*needed).max(extent);
            }
        }
        let mut count = 0;
        for n in &mut graph.nodes {
            let node = &mut **n;
            let extent = demand.get(&node.id).copied().unwrap_or(0);
            for i in node.chain.iter_mut().take(extent) {
                if let Some(ext) = &mut i.external {
                    let mut processor = bind(&i.id, &i.device)?;
                    if i.device.plugin.as_ref().is_some_and(|p| p.instrument) {
                        processor.notes(&node.source.plugin_notes)
                    }
                    ext.processor = Some(processor);
                }
                if ids.contains(&i.id) {
                    i.capture = Some(vec![[0.; 2]; graph.frames]);
                    count += 1;
                }
            }
        }
        if count != ids.len() {
            return Err(Error::new(
                "E_IN_USE",
                "freeze",
                "Select an active insert outside a frozen prefix",
            ));
        }
        while graph.advance()? {}
        if graph.disk.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            return Err(Error::new("E_VERIFY", "freeze", "PCM read failed"));
        }
        let mut result = Map::new();
        for n in graph.nodes {
            for i in n.into_node().chain {
                if let Some(data) = i.capture {
                    result.insert(i.id, data);
                }
            }
        }
        Ok(result)
    }
    pub fn advance(&mut self) -> Result<bool> {
        if self.offset >= self.frames + self.latency() {
            return Ok(false);
        }
        self.run_window(1, false)?;
        Ok(true)
    }
    pub fn finish(self) -> Result<Render> {
        let width = self.staging.len();
        let workers = if self.frames.saturating_sub(self.offset) >= 8192 && width >= 2 {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(24).min(width))
        } else {
            1
        };
        self.finish_with_workers(workers)
    }
    pub fn finish_with_workers(mut self, workers: usize) -> Result<Render> {
        if !(1..=24).contains(&workers) {
            return Err(Error::new("E_RANGE", "workers", "Choose 1 to 24 workers"));
        }
        let mut run = || -> Result<()> {
            let end = self.frames + self.latency();
            while self.offset < end {
                let n = (end - self.offset).div_ceil(BLOCK).min(WINDOW);
                self.run_window(n, workers > 1)?;
            }
            Ok(())
        };
        if workers == 1 {
            run()?;
        } else {
            offline_pool(workers)?.install(run)?;
        }
        if self.disk.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            return Err(Error::new("E_VERIFY", "stream", "A PCM page read failed"));
        }
        let master = self.nodes.pop().unwrap().into_node().output;
        let mut dry = Map::new();
        let mut stems = Map::new();
        for n in self.nodes.into_iter().map(workers::Task::into_node) {
            if !n.output.is_empty() {
                dry.insert(n.id.clone(), n.dry);
                stems.insert(n.id, n.output);
            }
        }
        Ok(Render { master, dry, stems })
    }
}

/// Stored as interleaved little-endian binary32. Never infer a size or path
/// from an untrusted header. Length is derived from the timeline.
pub fn read_freeze(root: &Path, key: &str, frames: usize) -> Result<Vec<Stereo>> {
    use std::io::Read;
    let bad = || {
        Error::new(
            "E_VERIFY",
            "freeze",
            "Invalid frozen audio digest, length or samples",
        )
    };
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) || frames > 125_000_000 {
        return Err(bad());
    }
    let file = std::fs::File::open(root.join(format!("assets/{key}.freeze")))?;
    if file.metadata()?.len() != frames as u64 * 8 {
        return Err(bad());
    }
    let mut bytes = vec![0u8; frames * 8];
    file.take(frames as u64 * 8).read_exact(&mut bytes)?;
    if blake3::hash(&bytes).to_hex().as_str() != key {
        return Err(bad());
    }
    let samples: Vec<_> = bytes
        .chunks_exact(8)
        .map(|b| {
            [
                f32::from_le_bytes(b[..4].try_into().unwrap()),
                f32::from_le_bytes(b[4..].try_into().unwrap()),
            ]
        })
        .collect();
    if samples.iter().flatten().any(|s| !s.is_finite()) {
        return Err(bad());
    }
    Ok(samples)
}
