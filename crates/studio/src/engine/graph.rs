//! Acyclic render plan. Each live slot holds one pre/post window. Staging
//! slots are shared across levels. Neither grows with the length of the song.
use super::{dsp::*, events, fx, *};
use alujo_dsp::{environment::AudioFp, math::wide::clamp};
use alujo_kernel::BLOCK;
use alujo_time::{TempoMap, Tick};
use rayon::prelude::*;
use std::collections::BTreeSet;
const WINDOW: usize = 64;
mod live;
mod mix;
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
    slot: usize,
    pre: bool,
    delay: Delay,
    gain: f64,
}
#[derive(Clone, PartialEq)]
pub(super) struct Curve {
    pub(super) key: String,
    points: Vec<(usize, f64)>,
    eq_control: fx::EqControl,
}
impl Curve {
    pub(super) fn value(&self, time: usize) -> f64 {
        let i = self.points.partition_point(|&(frame, _)| frame <= time);
        let (a, x) = self.points[i.saturating_sub(1)];
        if i == 0 || i == self.points.len() {
            return x;
        }
        let (b, y) = self.points[i];
        blend(x, y, (time - a) as f64 / (b - a) as f64)
    }
}
pub(super) fn lanes(p: &Project, map: &TempoMap, id: &str) -> Vec<Curve> {
    p.lanes
        .values()
        .filter(|l| l.target == id)
        .map(|l| Curve {
            key: l.param.clone(),
            eq_control: fx::EqControl::parse(&l.param),
            points: l
                .points
                .iter()
                .map(|a| (map.frame_at(Tick(a.at)).0 as usize, a.value))
                .collect(),
        })
        .collect()
}
struct Insert {
    id: String,
    side: Option<Input>,
    fx: fx::Fx,
    automation: Vec<Curve>,
    device: Device,
    time_offset: usize,
    bpm: f64,
}
impl Insert {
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
        if !self.automation.is_empty() {
            if self.device.kind == "eq" {
                for lane in &self.automation {
                    self.fx.automate_eq(lane.eq_control, lane.value(time));
                }
            } else {
                let mut changed = false;
                for lane in &self.automation {
                    let current = self.device.params.get_mut(&lane.key).unwrap();
                    let next = lane.value(time);
                    changed |= current.to_bits() != next.to_bits();
                    *current = next;
                }
                if changed {
                    self.fx.configure(&self.device, self.bpm);
                }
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
    automation: Vec<Curve>,
    pan: f64,
    level: f64,
    dry: Vec<Stereo>,
    output: Vec<Stereo>,
}
#[derive(Clone)]
struct Scratch {
    pre: Block,
    post: Block,
}
impl Default for Scratch {
    fn default() -> Self {
        Self {
            pre: [[0.; 2]; BLOCK],
            post: [[0.; 2]; BLOCK],
        }
    }
}
impl Node {
    fn gesture(&mut self, param: &str, value: f64, active: bool) {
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
        self.gain = self.mode.matrix(self.pan, self.pan_right, db(self.level));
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
            for input in &mut self.inputs {
                let slot = &buffers[input.slot][block];
                let src = if input.pre { &slot.pre } else { &slot.post };
                if input.delay.len() == 0 {
                    for (pair, sample) in sum.iter_mut().zip(src) {
                        for i in 0..2 {
                            pair[i] += sample[i] as f64 * input.gain;
                        }
                    }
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
            for insert in &mut self.chain {
                meter.begin(&insert.id);
                for (j, x) in temp.pre.iter_mut().enumerate() {
                    *x = insert.process(start + j, *x, buffers, block * BLOCK + j);
                }
                meter.insert(&insert.id);
            }
            for j in 0..BLOCK {
                let frame = start + j;
                let mut x = temp.pre[j];
                if self.mute {
                    x = [0.; 2];
                }
                temp.pre[j] = x;
                let time = frame.saturating_sub(self.output_delay);
                if !self.automation.is_empty() {
                    for lane in &self.automation {
                        match lane.key.as_str() {
                            "pan" if !self.held.pan => self.pan = lane.value(time),
                            "pan_right" if !self.held.pan_right => {
                                self.pan_right = lane.value(time)
                            }
                            "gain_db" if !self.held.level => {
                                self.level = clamp(lane.value(time), -144., 48.)
                            }
                            _ => (),
                        }
                    }
                    let level = db(self.level);
                    self.gain = self.mode.matrix(self.pan, self.pan_right, level);
                }
                let out = self.gain.process(x);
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
    nodes: Vec<Node>,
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
        Self::compile_mode(p, root, stems, quick, false)
    }
    fn compile_mode(
        p: &Project,
        root: &Path,
        stems: bool,
        quick: Option<[i64; 2]>,
        live: bool,
    ) -> Result<Self> {
        let _fp = AudioFp::enter();
        p.validate()?;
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
        let origin = frame(preroll_tick(p, lo));
        let write_start = frame(lo);
        let end = frame(hi);
        let frames = end.saturating_sub(write_start);
        let copies = if stems { 1 + 2 * p.tracks.len() } else { 1 };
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
            sample_budget = sample_budget.checked_sub(a.frames).ok_or_else(|| {
                Error::new(
                    "E_RANGE",
                    key,
                    "Stored PCM exceeds the 125 million frame sample budget",
                )
            })?;
        }
        let mut sources = events::compile(p, &map, root)?;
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
        let mut locations: Map<(usize, usize)> = Map::new();
        let mut nodes = vec![];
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
                let (slot, time) = locations[&edge.from];
                let (gain, pre) = match &edge.kind {
                    Route::Main => (1., false),
                    Route::Send(key) => {
                        let s = &p.sends[key];
                        (db(s.gain_db), s.pre)
                    }
                    Route::Side(key) => {
                        sides.insert(key.clone(), (slot, time));
                        continue;
                    }
                };
                reserve(input_delay - time)?;
                inputs.push(Input {
                    slot,
                    pre,
                    gain,
                    delay: Delay::new(input_delay - time),
                });
            }
            let track = p.tracks.get(&id);
            let ids = track.map_or(&p.master, |t| &t.chain);
            let mut chain = Vec::new();
            let mut output_delay = input_delay;
            for key in ids {
                let d = &p.devices[key];
                if d.bypass || matches!(d.kind.as_str(), "synth" | "sampler" | "drums") {
                    continue;
                }
                if let Some(&(_, time)) = sides.get(key) {
                    reserve(output_delay - time)?;
                }
                let side = sides.get(key).map(|&(slot, time)| Input {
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
                let bpm = p.tempo[0].bpm;
                let mut fx = fx::Fx::new(d, rate, bpm);
                if !automation.is_empty() {
                    fx.configure(&device, bpm);
                }
                chain.push(Insert {
                    id: key.clone(),
                    fx,
                    device,
                    side,
                    bpm,
                    automation,
                    time_offset: output_delay,
                });
                output_delay += fx::latency(d, rate);
            }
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
            let heard = listen.heard(&id);
            let automation = lanes(p, &map, &id);
            let dry = if stems && track.is_some() {
                allocate()?
            } else {
                vec![]
            };
            let output = if !live && (stems || track.is_none()) {
                allocate()?
            } else {
                vec![]
            };
            nodes.push(Node {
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
        let slots = |size| {
            (0..size)
                .map(|_| vec![Scratch::default(); if live { 1 } else { WINDOW }])
                .collect()
        };
        Ok(Self {
            nodes,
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

    /// Move state of unchanged inserts between identically positioned plans.
    /// Sources in a replacement plan must first be chased to that position.
    pub fn transfer_state(&mut self, old: &mut Self) -> usize {
        if old.offset != self.offset || old.rate != self.rate {
            return 0;
        }
        let mut moved = 0;
        let mut by_id: Map<_> = old
            .nodes
            .iter_mut()
            .flat_map(|n| n.chain.iter_mut())
            .map(|i| (i.id.clone(), i))
            .collect();
        for n in &mut self.nodes {
            for i in &mut n.chain {
                if let Some(prev) = by_id.remove(&i.id)
                    && prev.device == i.device
                    && prev.time_offset == i.time_offset
                    && prev.automation == i.automation
                    && prev.bpm == i.bpm
                {
                    std::mem::swap(&mut prev.fx, &mut i.fx);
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
            let process = |(node, stage): (&mut Node, &mut Vec<Scratch>)| {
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
            rayon::ThreadPoolBuilder::new()
                .num_threads(workers)
                .build()
                .map_err(|e| Error::new("E_BUSY", "workers", e))?
                .install(run)?;
        }
        let master = self.nodes.pop().unwrap().output;
        let mut dry = Map::new();
        let mut stems = Map::new();
        for n in self.nodes {
            if !n.output.is_empty() {
                dry.insert(n.id.clone(), n.dry);
                stems.insert(n.id, n.output);
            }
        }
        Ok(Render { master, dry, stems })
    }
}
