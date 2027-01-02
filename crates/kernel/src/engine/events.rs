//! Compile musical time to local sample positions once. A clip can refer to
//! shared content while having independent looping, gain and pitch.
use super::{dsp::*, synth, *};
use alujo_dsp::{
    math::wide::{clamp, exp, exp2, ln, max, min, sin, tanh},
    random::philox,
};
use alujo_time::{TempoMap, Tick};
use std::{f64::consts::TAU, sync::Arc};

// The per-note lanes are relative to the original attack, including for a
// clipped start. Convert them to absolute sample times outside the callback.
#[derive(PartialEq)]
struct Expression([Vec<(i64, f64)>; 3]);
impl Expression {
    fn compile(n: &Note, at: i64, map: &TempoMap, budget: &mut usize) -> Result<Option<Box<Self>>> {
        if n.expr.is_empty() {
            return Ok(None);
        }
        let mut lanes = Self(Default::default());
        for (name, lane) in ["pitch", "timbre", "pressure"]
            .into_iter()
            .zip(&mut lanes.0)
        {
            if let Some(points) = n.expr.get(name) {
                *budget = budget.checked_sub(points.len()).ok_or_else(|| {
                    Error::new("E_RANGE", "expr", "Too many compiled expression points")
                })?;
                for p in points {
                    let tick = at + p.at.clamp(0, n.length);
                    lane.push((map.frame_at(Tick(tick)).0, p.value));
                }
                lane.sort_by_key(|p| p.0);
            }
        }
        Ok(lanes
            .0
            .iter()
            .any(|v| !v.is_empty())
            .then(|| Box::new(lanes)))
    }

    fn modulation(&self, frame: i64) -> [f64; 3] {
        let read = |i: usize, default: f64| {
            let lane = &self.0[i];
            let idx = lane.partition_point(|(at, _)| *at <= frame);
            if idx == 0 {
                return default;
            }
            let (a, x) = lane[idx - 1];
            if let Some(&(b, y)) = lane.get(idx) {
                blend(x, y, (frame - a) as f64 / (b - a) as f64)
            } else {
                x
            }
        };
        // Semitones, cutoff in octaves around neutral CC74 and +50% at full pressure.
        [
            clamp(read(0, 0.), -48., 48.),
            4. * (clamp(read(1, 0.5), 0., 1.) - 0.5),
            0.5 * clamp(read(2, 0.), 0., 1.),
        ]
    }
}
enum Kind {
    Synth(Arc<Device>, f64, Option<Box<Expression>>),
    Drum(Drum),
    Sample(Sample),
}
struct Event {
    start: usize,
    off: usize,
    velocity: f64,
    key: f64,
    pan: [f64; 2],
    kind: Kind,
    seed: u64,
    choke: u8,
    fade: Fade,
}

#[derive(Clone, Copy)]
struct Fade {
    start: i64,
    end: usize,
    fade_in: usize,
    fade_out: usize,
    shape: u8,
}
impl Fade {
    fn gain(self, frame: usize) -> f64 {
        let mut v = 1.;
        if self.fade_in != 0 {
            v = min(
                v,
                (frame as i64 - self.start).max(0) as f64 / self.fade_in as f64,
            );
        }
        if self.fade_out != 0 {
            v = min(
                v,
                self.end.saturating_sub(frame) as f64 / self.fade_out as f64,
            );
        }
        match self.shape {
            1 => sin(v * TAU * 0.25),
            2 => v * v,
            3 => v * v * (3. - 2. * v),
            _ => v,
        }
    }
}

struct Sample {
    elapsed: usize,
    data: Arc<stream::Pcm>,
    line: Arc<Vec<(i64, f64)>>,
    start: usize,
    end: usize,
    step: f64,
    looped: Option<(usize, usize)>,
    loop_sustain: bool,
    reverse: bool,
    env: Option<Adsr>,
    filter: Option<Coeff>,
    drive: f64,
}

struct Drum {
    tone: f64,
    noise: f64,
    hz: f64,
    sweep: f64,
    decay: f64,
    drive: f64,
    filter: Coeff,
}

struct Pad {
    tone: f64,
    noise: f64,
    hz: f64,
    sweep: f64,
    decay: f64,
    drive: f64,
    cutoff: f64,
    choke: f64,
}
fn percussion(name: Option<&str>, key: u8, velocity: f64) -> Pad {
    let (pitch, decay, grit) = match name {
        Some("electro") => (0.83, 1.6, 1.45),
        Some("room") => (1.04, 1.42, 0.8),
        Some("tape") => (0.94, 1.11, 2.),
        Some("metal") => (1.24, 0.82, 1.3),
        _ => (1., 1., 1.),
    };
    let (frequency, ms, noise, choke, sweep) = match key {
        35 | 36 => (49., 300., 0.035, 0., 2.5),
        38 | 40 => (187., 230., 0.65, 0., 0.32),
        37 | 39 => (350., 115., 0.82, 0., 0.12),
        42 | 44 => (6221., 77., 0.94, 1., 0.),
        46 => (6221., 480., 0.94, 1., 0.),
        49 | 51 | 52 | 55 | 57 | 59 => (4021., 1050., 0.91, 0., 0.),
        _ => (120. * exp2((key as f64 - 45.) / 12.), 230., 0.12, 0., 0.49),
    };
    let dynamics = 0.7 + 0.3 * velocity;

    Pad {
        tone: 1. - noise,
        noise: noise * dynamics,
        hz: frequency * pitch,
        sweep,
        decay: ms * decay,
        drive: grit,
        cutoff: if noise > 0.7 {
            5200. * dynamics
        } else {
            15000. * dynamics
        },
        choke,
    }
}
/// Pad defaults at full velocity. Reset drops the override and restores
/// velocity-sensitive cutoff.
pub fn pad_defaults(name: &str, key: u8) -> Map<f64> {
    let d = percussion(Some(name), key, 1.);
    [
        ("tune", 0.),
        ("decay_ms", d.decay),
        ("cutoff", d.cutoff),
        ("drive", d.drive),
        ("pan", 0.),
        ("choke", d.choke),
    ]
    .into_iter()
    .map(|(k, v)| (format!("pad{key}_{k}"), v))
    .collect()
}

impl Drum {
    fn new(d: &Device, key: u8, velocity: f64, rate: f64) -> (Self, f64, u8) {
        let pad = |s: &str, v| d.params.get(&format!("pad{key}_{s}")).copied().unwrap_or(v);
        let Pad {
            tone,
            noise,
            hz,
            sweep,
            decay,
            drive,
            cutoff,
            choke,
        } = percussion(d.preset.as_deref(), key, velocity);
        let drum = Self {
            tone,
            noise,
            hz: hz * exp2(clamp(pad("tune", 0.), -48., 48.) / 12.),
            sweep,
            decay: max(0.008, pad("decay_ms", decay) / 1000.),
            drive: pad("drive", drive),
            filter: Coeff::new(pad("cutoff", cutoff), rate, 0.707),
        };
        (drum, pad("pan", 0.), pad("choke", choke) as u8)
    }
}

#[derive(Clone)]
struct Playing {
    last: [f64; 2],
    missing: usize,
    index: usize,
    osc: Option<synth::Voice>,
    level: f64,
    pos: f64,
    looped: bool,
    filter: [Svf; 2],
    done: bool,
}
impl Playing {
    fn next(&mut self, ev: &Event, frame: usize, rate: f64) -> [f64; 2] {
        let age = frame - ev.start;
        let released = frame >= ev.off;
        let mut x = match &ev.kind {
            Kind::Synth(_, _, expr) => {
                let osc = self.osc.as_mut().unwrap();
                if age.is_multiple_of(16)
                    && let Some(curves) = expr
                {
                    osc.express(curves.modulation(frame as i64));
                }
                let x = osc.tick(age, released);
                self.level = osc.level();
                self.done = released && self.level < 1e-5;
                x
            }
            Kind::Drum(d) => {
                let t = age as f64 / rate;
                self.done = t >= d.decay * 1.7;
                let env = exp(-6. * t / d.decay);
                let n = philox(ev.seed as u32, (ev.seed >> 32) as u32, age as u64, 0)[0] as i32
                    as f64
                    / 2147483648.;
                let v =
                    d.tone * sin(TAU * (d.hz * t + d.sweep * (1. - exp(-95. * t)))) + d.noise * n;
                self.level = env;
                let mode = if d.noise > 0.7 { 1 } else { 0 };
                let y = self.filter[0].tick(tanh(v * d.drive) * env, d.filter, mode);
                [y * 0.72; 2]
            }
            Kind::Sample(s) => {
                // Absolute phase preserves the interpolation window and avoids
                // accumulating different rounding errors on either side of a cut.
                if s.env.is_none() {
                    self.pos = s.start as f64 + (s.elapsed + age) as f64 * s.step;
                }
                let looped = s.looped.filter(|_| !(s.loop_sustain && released));
                if let Some((lo, hi)) = looped
                    && self.pos >= hi as f64
                {
                    self.pos = lo as f64 + (self.pos - hi as f64) % ((hi - lo) as f64);
                    self.looped = true;
                }
                if self.pos >= s.end as f64 || (released && s.env.is_none()) {
                    self.done = true;
                    return [0.; 2];
                }
                let pos = if s.reverse {
                    (s.end - 1) as f64 - (self.pos - s.start as f64)
                } else {
                    self.pos
                };
                let pos = max(s.start as f64, pos) - s.start as f64;
                let lp = looped.map(|(a, b)| (a - s.start, b - s.start));
                let mut missed = false;
                let mut sample = |i: usize| {
                    if i >= s.end - s.start {
                        return None;
                    }
                    let v = s.data.sample(s.start + i, s.reverse);
                    missed |= v.is_none();
                    v
                };
                let mut samples = if s.step == 1. {
                    sample(pos as usize).unwrap_or_default().map(f64::from)
                } else {
                    sinc_with(pos, s.step, lp, self.looped, sample)
                };
                if missed {
                    if self.missing == 0 {
                        s.data.miss();
                    }
                    self.missing = (self.missing + 1).min(32);
                    samples = self.last.map(|x| x * (32 - self.missing) as f64 / 32.);
                } else {
                    self.last = samples;
                    if self.missing > 0 {
                        self.missing -= 1;
                        samples = samples.map(|x| x * (32 - self.missing) as f64 / 32.);
                    }
                }
                if !s.line.is_empty() {
                    let frame = frame as i64;
                    let index = s.line.partition_point(|(t, _)| *t <= frame);
                    let (a, x) = s.line[index.saturating_sub(1)];
                    let (b, y) = s.line.get(index).copied().unwrap_or((a, x));
                    let g = if b > a {
                        x + (y - x) * (frame - a) as f64 / (b - a) as f64
                    } else {
                        x
                    };
                    samples[0] *= g;
                    samples[1] *= g;
                }
                self.pos += s.step;
                if let Some(env) = s.env {
                    let gain = env.tick(&mut self.level, age, released);
                    self.done = released && gain < 1e-5;
                    for (c, v) in samples.iter_mut().enumerate() {
                        if s.drive > 0. {
                            *v = tanh(*v * s.drive);
                        }
                        if let Some(coeff) = s.filter {
                            *v = self.filter[c].tick(*v, coeff, 0);
                        }
                        *v *= gain;
                    }
                }
                samples
            }
        };
        let gain = ev.fade.gain(frame) * ev.velocity;
        for (c, v) in x.iter_mut().enumerate() {
            *v *= ev.pan[c] * gain;
        }
        x
    }
}

#[derive(Default)]
pub(super) struct Source {
    pub(super) plugin_notes: Vec<PluginNote>,
    events: Vec<Event>,
    next: usize,
    active: Vec<Playing>,
    prev: Option<f64>,
    automation: Vec<graph::Curve>,
    clock: graph::control::TempoClock,
}
pub(super) struct Voices {
    active: Vec<Playing>,
    next: usize,
    prev: Option<f64>,
}
impl Source {
    pub(super) fn history_bytes(&self) -> usize {
        self.active.capacity() * size_of::<Playing>()
    }
    pub(super) fn voices(&self) -> Voices {
        Voices {
            active: Vec::with_capacity(self.active.capacity()),
            next: 0,
            prev: None,
        }
    }
    pub(super) fn save(&self, state: &mut Voices) {
        state.active.clone_from(&self.active);
        state.next = self.next;
        state.prev = self.prev;
    }
    pub(super) fn restore(&mut self, state: &Voices) {
        self.active.clone_from(&state.active);
        self.next = state.next;
        self.prev = state.prev;
    }
    fn add(&mut self, budget: &mut usize, event: Event) -> Result<()> {
        if self.events.len() >= 200_000 || *budget == 0 {
            return Err(Error::new("E_RANGE", "clips", "Too many compiled events"));
        }
        *budget -= 1;
        self.events.push(event);
        Ok(())
    }
    pub(super) fn retain_state(&mut self, previous: &Self) {
        if self.automation != previous.automation {
            return;
        }
        for current in &mut self.active {
            let ev = &self.events[current.index];
            if let Some(voice) = previous.active.iter().find(|v| {
                let e = &previous.events[v.index];
                ev.start == e.start
                    && ev.off == e.off
                    && ev.seed == e.seed
                    && ev.key == e.key
                    && match (&ev.kind, &e.kind) {
                        (Kind::Synth(a, _, ex), Kind::Synth(b, _, ey)) => a == b && ex == ey,
                        (Kind::Sample(a), Kind::Sample(b)) => {
                            a.start == b.start
                                && a.elapsed == b.elapsed
                                && a.end == b.end
                                && a.looped == b.looped
                                && a.step == b.step
                                && a.reverse == b.reverse
                        }
                        (Kind::Drum(_), Kind::Drum(_)) => true,
                        _ => false,
                    }
            }) {
                let index = current.index;
                *current = voice.clone();
                current.index = index;
            }
        }
    }
    fn start(&mut self, rate: f64) {
        let index = self.next;
        self.next += 1;
        let ev = &self.events[index];
        if ev.choke != 0 {
            self.active
                .retain(|v| self.events[v.index].choke != ev.choke);
        }
        let mut osc = None;
        let mut pos = 0.;
        let max_voices = match &ev.kind {
            Kind::Synth(d, bpm, _) => {
                osc = Some(synth::Voice::new(
                    (d, &self.automation),
                    rate,
                    *bpm,
                    ev.start,
                    ev.key,
                    self.prev,
                    ev.seed,
                ));
                self.prev = Some(ev.key);
                if d.params.get("mono").copied().unwrap_or(0.) != 0. {
                    1
                } else {
                    16
                }
            }
            Kind::Sample(s) => {
                pos = s.start as f64;
                128
            }
            _ => 128,
        };
        if self.active.len() >= max_voices {
            let victim = self
                .active
                .iter()
                .enumerate()
                .min_by_key(|(_, v)| {
                    let released = self.events[v.index].off <= ev.start;
                    (
                        !released,
                        if released {
                            (v.level * 1e9) as usize
                        } else {
                            0
                        },
                        v.index,
                    )
                })
                .unwrap()
                .0;
            self.active.remove(victim);
        }
        self.active.push(Playing {
            last: [0.; 2],
            missing: 0,
            index,
            osc,
            level: 0.,
            pos,
            looped: false,
            filter: Default::default(),
            done: false,
        });
    }
    /// Restore held voices at the warm-up boundary. Event compilation has
    /// already resolved probability and round robin in full project order.
    pub fn chase(&mut self, frame: usize, rate: f64) {
        while let Some(ev) = self.events.get(self.next)
            && ev.start < frame
        {
            let age = frame - ev.start;
            let sounding = match &ev.kind {
                Kind::Drum(d) => (age as f64) < rate * d.decay * 1.7,
                _ => ev.off > frame,
            };
            if !sounding {
                // Even a note ending before preroll may have stopped a held
                // voice in its choke group or replaced a monophonic voice.
                if ev.choke != 0 {
                    self.active
                        .retain(|v| self.events[v.index].choke != ev.choke);
                }
                if let Kind::Synth(d, _, _) = &ev.kind {
                    self.prev = Some(ev.key);
                    if d.params.get("mono").copied().unwrap_or(0.) != 0. {
                        self.active.retain(|v| v.osc.is_none());
                    }
                }
                self.next += 1;
                continue;
            }
            self.start(rate);
            let v = self.active.last_mut().unwrap();
            if let Some(voice) = &mut v.osc {
                voice.chase(age);
                voice.sync(&self.clock, self.events[v.index].start, frame);
                for lane in &self.automation {
                    voice.automate(&lane.key, lane.value(frame));
                }
                v.level = voice.level();
            }
            if let Kind::Sample(s) = &self.events[v.index].kind {
                v.pos += age as f64 * s.step;
                if let Some(env) = s.env {
                    v.level = env.held(age);
                }
            }
        }
    }

    pub fn tick(&mut self, frame: usize, rate: f64) -> [f64; 2] {
        while self.events.get(self.next).is_some_and(|e| e.start <= frame) {
            self.start(rate);
        }
        let mut mix = [0.; 2];
        for v in &mut self.active {
            if let Some(voice) = &mut v.osc {
                let start = self.events[v.index].start;
                if frame.is_multiple_of(16) || frame == start {
                    voice.sync(&self.clock, start, frame)
                }
                voice.interpolate(frame, &self.automation);
            }
            let x = v.next(&self.events[v.index], frame, rate);
            mix[0] += x[0];
            mix[1] += x[1];
        }
        self.active.retain(|v| !v.done);
        mix
    }
}

pub(super) fn streamable(p: &Project, asset: &str) -> bool {
    p.assets
        .get(asset)
        .is_some_and(|a| a.frames > p.sample_rate as usize * 2)
        && !p
            .contents
            .values()
            .any(|c| c.asset.as_deref() == Some(asset) && c.warp.is_some())
}
fn request(
    cache: &mut stream::Bank,
    root: &Path,
    asset: &str,
    project: &Project,
) -> Result<Arc<stream::Pcm>> {
    if let Some(data) = cache.files.get(asset) {
        return Ok(data.clone());
    }
    if streamable(project, asset) {
        return cache.load(
            &root.join("assets").join(format!("{asset}.wav")),
            asset,
            project.sample_rate,
            project.assets[asset].frames,
        );
    }
    let (actual_rate, pcm) = crate::audio::read(&root.join("assets").join(format!("{asset}.wav")))
        .map_err(|e| Error::new("E_ASSET_MISSING", asset, e.message))?;
    let rate = project.sample_rate;
    if project
        .assets
        .get(asset)
        .is_none_or(|a| a.frames != pcm.len())
        || actual_rate != rate
        || crate::pcm_hash(rate, &pcm).to_hex().as_str() != asset
    {
        return Err(Error::new(
            "E_ASSET_MISSING",
            asset,
            "PCM length, digest or sample rate differs",
        ));
    }
    let arc = stream::Pcm::memory(pcm);
    cache.files.insert(asset.into(), arc.clone());
    Ok(arc)
}

fn pick_regions<'a>(
    d: &'a Device,
    key: u8,
    v: u8,
    count: &mut std::collections::BTreeMap<(u8, u8, u8), usize>,
) -> impl Iterator<Item = &'a Region> {
    let matching = d
        .regions
        .iter()
        .filter(move |r| (r.lo..=r.hi).contains(&key) && (r.vel_lo..=r.vel_hi).contains(&v));
    let mut groups = std::collections::BTreeMap::new();
    for r in matching.clone().filter(|r| r.round_robin > 0) {
        let n = groups.entry((r.vel_lo, r.vel_hi)).or_insert(0);
        *n = usize::max(*n, r.round_robin as usize);
    }
    for (&(lo, hi), n) in &mut groups {
        let pos = count.entry((key, lo, hi)).or_default();
        *n = 1 + *pos % *n;
        *pos += 1;
    }
    matching.filter(move |r| {
        r.round_robin == 0 || r.round_robin as usize == groups[&(r.vel_lo, r.vel_hi)]
    })
}

pub(super) fn compile(
    project: &Project,
    map: &TempoMap,
    root: &Path,
    clock: &graph::control::TempoClock,
    cache: &mut stream::Bank,
    origin: usize,
    selection: Option<&ExportRouting<'_>>,
) -> Result<Map<Source>> {
    let rate = project.sample_rate as f64;

    let mut event_budget = 500_000;
    let mut expr_budget = 2_000_000;
    let mut work_budget = 32_000_000usize;
    let mut output: Map<Source> = Map::new();
    let frame = |t| map.frame_at(Tick(t)).0.max(0) as usize;
    for (track_id, track) in &project.tracks {
        let external = track.chain.iter().any(|id| {
            !project.devices[id].bypass
                && project.devices[id]
                    .plugin
                    .as_ref()
                    .is_some_and(|r| r.instrument)
        });
        let device = track.chain.iter().find(|id| {
            let d = &project.devices[*id];
            matches!(d.kind.as_str(), "synth" | "sampler" | "drums")
        });
        // A bypassed hosted instrument should not turn into an implicit
        // default synth. An explicitly selected native voice remains usable.
        let implicit_bypassed = device.is_none()
            && !external
            && track.chain.iter().any(|id| {
                project.devices[id]
                    .plugin
                    .as_ref()
                    .is_some_and(|r| r.instrument)
            });
        let instrument = Arc::new(
            device
                .map(|id| project.devices[id].clone())
                .unwrap_or_default(),
        );
        let automation = device
            .map(|id| graph::lanes(project, map, id))
            .unwrap_or_default();
        if instrument.kind == "synth" {
            output.entry(track_id.clone()).or_default().automation = automation.clone();
        }
        if instrument.kind == "drums" {
            for key in 0..128 {
                let layers = instrument
                    .regions
                    .iter()
                    .filter(|r| (r.lo..=r.hi).contains(&key))
                    .map(|r| (r.vel_lo, r.vel_hi))
                    .collect::<std::collections::BTreeSet<_>>();
                if layers.len() > 8 {
                    return Err(Error::new(
                        "E_RANGE",
                        track_id,
                        "A drum pad supports eight velocity layers",
                    ));
                }
            }
        }
        let local = selection.is_none_or(|path| path.source(track_id, track_id));
        if !local && !instrument.regions.iter().any(|r| r.bus.is_some()) {
            continue;
        }
        let mut notes = Vec::new();
        for (id, clip) in project
            .clips
            .iter()
            .filter(|(_, c)| !c.mute && c.track == *track_id)
        {
            let data = &project.contents[&clip.content];
            let end = clip.at + clip.length;
            let [left, right] = clip
                .audio
                .as_ref()
                .and_then(|e| e.fade_trim)
                .unwrap_or_default();
            let start_tick = clip.at - left;
            let end_tick = end + right;
            let duration = end_tick - start_tick;
            let absolute = |tick| map.frame_at(Tick(tick)).0;
            let mut fade = Fade {
                shape: clip.audio.as_ref().map_or(0, |a| a.shape),
                start: absolute(start_tick),
                end: frame(end_tick),
                fade_in: (absolute(start_tick + clip.fade_in.min(duration)) - absolute(start_tick))
                    .max(0) as usize,
                fade_out: (absolute(end_tick) - absolute(end_tick - clip.fade_out.min(duration)))
                    .max(0) as usize,
            };
            let envelope = clip
                .envelope_frames
                .as_ref()
                .filter(|_| data.frame_locked());
            if let Some(env) = envelope {
                fade.start = absolute(clip.at) + env.start;
                fade.end = (absolute(clip.at) + env.end).max(0) as usize;
                fade.fade_in = env.fade_in as usize;
                fade.fade_out = env.fade_out as usize;
            }
            let step = clip.loop_ticks.unwrap_or(clip.length);
            let shift = clip.loop_ticks.map_or(clip.offset, |l| clip.offset % l);
            let mut base = clip.at - shift;
            let gain = db(clip.gain_db)
                * if clip.audio.as_ref().is_some_and(|a| a.invert) {
                    -1.
                } else {
                    1.
                };
            let delay = clip.audio.as_ref().map_or(0, |a| a.delay as usize);
            fade.start += delay as i64;
            let line = Arc::new(
                clip.audio
                    .iter()
                    .flat_map(|a| &a.line)
                    .enumerate()
                    .map(|(i, p)| {
                        let at = envelope.map_or_else(
                            || absolute(clip.at + p.at),
                            |env| absolute(clip.at) + env.line[i],
                        );
                        (at + delay as i64, db(p.value))
                    })
                    .collect::<Vec<_>>(),
            );
            // Reject pathological loop and region products before expansion.
            // Bound even completely muted or out-of-range event scans.
            let loops = if clip.loop_ticks.is_some() {
                (end - base) as usize / step as usize + 1
            } else {
                1
            };
            let cost = loops
                .saturating_mul(data.notes.len().max(1))
                .saturating_mul(instrument.regions.len().max(1));
            work_budget = work_budget.checked_sub(cost).ok_or_else(|| {
                Error::new(
                    "E_RANGE",
                    id,
                    "Clip expansion exceeds the scheduling budget",
                )
            })?;
            let mut cycle = 0;
            while base < end {
                let stop = if clip.loop_ticks.is_none() {
                    end
                } else {
                    end.min(base + step)
                };
                let begin = base.max(clip.at);
                if local && let Some(asset) = &data.asset {
                    let pcm = request(cache, root, asset, project)?;
                    let warp = data
                        .warp
                        .as_ref()
                        .map(|w| w.resolve(map, base))
                        .transpose()?;
                    let pcm = if let Some(w) = &warp {
                        let mut h = blake3::Hasher::new();
                        for pair in &w.markers {
                            h.update(&(pair[1] as u64).to_le_bytes());
                        }
                        let key = format!("warp/{}/{}", clip.content, h.finalize());
                        if let Some(v) = cache.files.get(&key) {
                            v.clone()
                        } else {
                            cache.warp_budget = cache
                                .warp_budget
                                .checked_sub(w.markers.last().unwrap()[1])
                                .ok_or_else(|| {
                                    Error::new(
                                        "E_RANGE",
                                        "warp",
                                        "Warped PCM exceeds sample budget",
                                    )
                                })?;
                            let stretched = stream::Pcm::memory(crate::audio::warp::stretch(
                                &pcm.ram,
                                project.sample_rate,
                                w,
                            )?);
                            cache.files.insert(key, stretched.clone());
                            stretched
                        }
                    } else {
                        pcm
                    };
                    let elapsed = clip.elapsed_in(map, begin, data.frame_locked()) as usize;
                    let offset = elapsed.saturating_sub(delay);
                    let dst = |f| warp.as_ref().map_or(f, |w| w.destination(f));
                    let end_frame = data.end_frame.map_or(pcm.len(), dst).min(pcm.len());
                    let start_frame = dst(data.start_frame);
                    let step = exp2(clip.transpose as f64 / 12.);
                    if start_frame as f64 + offset as f64 * step < end_frame as f64 {
                        output.entry(track_id.clone()).or_default().add(
                            &mut event_budget,
                            Event {
                                start: frame(begin) + delay.saturating_sub(elapsed),
                                off: frame(stop),
                                velocity: gain,
                                key: 0.,
                                pan: [1.; 2],
                                seed: 0,
                                choke: 0,
                                fade,
                                kind: Kind::Sample(Sample {
                                    data: pcm,
                                    line: line.clone(),
                                    start: start_frame,
                                    end: end_frame,
                                    step,
                                    elapsed: offset,
                                    looped: None,
                                    loop_sustain: false,
                                    reverse: data.reverse,
                                    env: None,
                                    filter: None,
                                    drive: 0.,
                                }),
                            },
                        )?;
                    }
                }
                if external || (!implicit_bypassed && !instrument.bypass) {
                    for (key, n) in &data.notes {
                        let at = base + n.attack();
                        if n.mute || n.velocity == 0. || at >= stop || at + n.length <= begin {
                            continue;
                        }
                        if notes.len() >= 200_000 {
                            return Err(Error::new("E_RANGE", id, "Too many note events"));
                        }
                        let hash = blake3::hash(format!("{id}/{key}/{cycle}").as_bytes());
                        let seed = project.seed
                            ^ u64::from_le_bytes(hash.as_bytes()[..8].try_into().unwrap());
                        if (philox(seed as u32, (seed >> 32) as u32, 0, 0)[0] as f64)
                            >= n.chance * 4294967296.
                        {
                            continue;
                        }
                        let wheel = data
                            .cc
                            .get("1")
                            .and_then(|v| v.iter().rev().find(|p| p.at <= n.at))
                            .map_or(0., |p| p.value);
                        let key = (n.key as i32 + clip.transpose).clamp(0, 127) as u8;
                        notes.push((
                            at.max(begin),
                            at,
                            (at + n.length).min(stop),
                            key,
                            n,
                            seed,
                            gain,
                            wheel,
                            fade,
                        ));
                    }
                }
                if clip.loop_ticks.is_none() {
                    break;
                }
                base += step;
                cycle += 1;
            }
        }
        notes.sort_by_key(|row| row.0);
        let mut count = std::collections::BTreeMap::new();
        for (at, onset, end, key, n, seed, gain, wheel, fade) in notes {
            let start = frame(at);
            let off = frame(end).max(start + 1);
            if external {
                if !local {
                    continue;
                }
                let source = output.entry(track_id.clone()).or_default();
                if event_budget == 0 {
                    return Err(Error::new("E_RANGE", track_id, "External note limit"));
                }
                event_budget -= 1;
                source.plugin_notes.push(PluginNote {
                    start,
                    end: off,
                    key,
                    velocity: clamp(n.velocity * gain, 0., 1.),
                    release: n.release_velocity,
                });
                continue;
            }
            let pitch = key as f64 + n.detune_cents / 100.;
            let mut emit = |kind: Kind, target: &String, choke, pan, level| {
                if !local && target == track_id {
                    return Ok(());
                }
                let e = Event {
                    kind,
                    start,
                    off,
                    velocity: n.velocity * gain * level,
                    key: pitch,
                    pan: balance(pan),
                    seed,
                    choke,
                    fade,
                };
                output
                    .entry(target.clone())
                    .or_default()
                    .add(&mut event_budget, e)
            };
            let d = &*instrument;
            let regions = pick_regions(d, key, (n.velocity * 127. + 0.5) as u8, &mut count);

            if d.kind == "synth" {
                let bpm = project.bpm_at(at);
                let curves = Expression::compile(n, onset, map, &mut expr_budget)?;
                emit(
                    Kind::Synth(instrument.clone(), bpm, curves),
                    track_id,
                    0,
                    0.,
                    1.,
                )?;
            } else if d.kind == "drums" && !d.regions.iter().any(|r| (r.lo..=r.hi).contains(&key)) {
                let (drum, pan, choke) = Drum::new(d, key, n.velocity, rate);
                emit(Kind::Drum(drum), track_id, choke, pan, 1.)?;
            } else {
                for r in regions {
                    if (track.mute && r.bus.is_some())
                        || selection.is_some_and(|path| {
                            !path.source(track_id, r.bus.as_ref().unwrap_or(track_id))
                        })
                    {
                        continue;
                    }
                    let data = request(cache, root, &r.asset, project)?;
                    let end = r.end.unwrap_or(data.len()).min(data.len());
                    if r.start >= end {
                        return Err(Error::new(
                            "E_RANGE",
                            &r.asset,
                            "Sample region exceeds source",
                        ));
                    }
                    let looped = r
                        .loop_start
                        .zip(r.loop_end)
                        .filter(|&(a, b)| r.start <= a && a < b && b <= end);
                    let env = Adsr::new(
                        rate,
                        r.attack_ms,
                        r.decay_ms,
                        20. * ln(max(r.sustain, 1e-8)) / ln(10.),
                        r.release_ms,
                    );
                    let step = exp2(clamp(
                        ((pitch - r.root as f64) * r.keytrack
                            + r.tune
                            + r.wheel_tune * wheel
                            + r.vel_tune * n.velocity)
                            / 1200.,
                        -16.,
                        16.,
                    ));
                    let sample = Sample {
                        elapsed: 0,
                        line: Arc::default(),
                        data,
                        start: r.start,
                        end,
                        looped,
                        loop_sustain: r.loop_sustain,
                        step,
                        env: Some(env),
                        reverse: false,
                        filter: if r.cutoff >= 20000. {
                            None
                        } else {
                            Some(Coeff::new(r.cutoff, rate, 0.707))
                        },
                        drive: r.drive,
                    };
                    let level =
                        db(r.gain_db + n.velocity * r.vel_gain_db + wheel * r.wheel_gain_db);
                    emit(
                        Kind::Sample(sample),
                        r.bus.as_ref().unwrap_or(track_id),
                        r.choke,
                        r.pan,
                        level,
                    )?;
                }
            }
        }
    }
    for src in output.values_mut() {
        let only_synth = src.events.iter().all(|e| matches!(e.kind, Kind::Synth(..)));
        if src.events.iter().any(|e| matches!(e.kind, Kind::Synth(..))) {
            src.clock = clock.clone();
            synth::prepare();
        }
        src.active
            .reserve_exact(src.events.len().min(if only_synth { 16 } else { 128 }));
        src.events.sort_by_key(|e| e.start);
    }
    for source in output.values() {
        for event in &source.events {
            if let Kind::Sample(s) = &event.kind
                && event.off > origin
                && event.start <= origin + rate as usize / 2
            {
                let shift =
                    ((s.elapsed + origin.saturating_sub(event.start)) as f64 * s.step) as usize;
                let at = if s.reverse {
                    s.end.saturating_sub(shift.saturating_add(1))
                } else {
                    s.start.saturating_add(shift)
                };
                // Sinc interpolation spans both sides of a page boundary.
                if s.step != 1. {
                    let guard = if s.reverse {
                        at.saturating_add(8).min(s.data.len().saturating_sub(1))
                    } else {
                        at.saturating_sub(8)
                    };
                    cache.prime(&s.data, guard, s.reverse)?;
                }
                cache.prime(&s.data, at, s.reverse)?;
            }
        }
    }
    Ok(output)
}

/// Worker-thread random access to the audible clip before track inserts and
/// faders. Muted take lanes can still be inspected. Positions are clip-local.
pub struct ClipReader {
    source: Source,
    start: usize,
    frames: usize,
    cursor: usize,
    rate: u32,
    misses: Arc<std::sync::atomic::AtomicUsize>,
}
impl ClipReader {
    pub fn open(project: &Project, root: &Path, id: &str) -> Result<Self> {
        let _fp = alujo_dsp::environment::AudioFp::enter();
        let bad = || {
            Error::new(
                "E_RANGE",
                id,
                "Expected an audio clip with a registered asset",
            )
        };
        let mut clip = project.clips.get(id).ok_or_else(bad)?.clone();
        let content = project.contents.get(&clip.content).ok_or_else(bad)?;
        let key = content.asset.as_ref().ok_or_else(bad)?;
        let asset = project.assets.get(key).ok_or_else(bad)?;
        let mut single = Project {
            sample_rate: project.sample_rate,
            tempo: project.tempo.clone(),
            ..Default::default()
        };
        clip.mute = false;
        let track = clip.track.clone();
        single.tracks.insert(
            track.clone(),
            Track {
                kind: "audio".into(),
                ..Default::default()
            },
        );
        single
            .contents
            .insert(clip.content.clone(), content.clone());
        single.assets.insert(key.clone(), asset.clone());
        single.clips.insert(id.to_owned(), clip.clone());
        single.validate()?;
        let map = single.tempo_map()?;
        let start = map.frame_at(Tick(clip.at)).0 as usize;
        let frames = (map.frame_at(Tick(clip.at + clip.length)).0 as usize).saturating_sub(start);
        let clock = graph::control::TempoClock::new(&single, &map);
        let mut bank = stream::Bank::new(false);
        bank.warp_budget = 125_000_000usize.saturating_sub(asset.frames);
        let source = compile(&single, &map, root, &clock, &mut bank, start, None)?
            .remove(&track)
            .unwrap_or_default();
        Ok(Self {
            source,
            start,
            frames,
            cursor: 0,
            rate: single.sample_rate,
            misses: bank.misses,
        })
    }
    pub fn frames(&self) -> usize {
        self.frames
    }
    pub fn read(&mut self, start: usize, out: &mut [Stereo]) -> Result<usize> {
        let _fp = alujo_dsp::environment::AudioFp::enter();
        let n = out.len().min(self.frames.saturating_sub(start));
        out[n..].fill([0.; 2]);
        if n == 0 {
            return Ok(0);
        }
        let rate = f64::from(self.rate);
        if self.cursor != start {
            self.source.next = 0;
            self.source.active.clear();
            self.source.chase(self.start + start, rate);
        }
        for (j, x) in out[..n].iter_mut().enumerate() {
            *x = self
                .source
                .tick(self.start + start + j, rate)
                .map(|s| s as f32);
        }
        self.cursor = start + n;
        if self.misses.load(std::sync::atomic::Ordering::Relaxed) != 0 {
            return Err(Error::new(
                "E_VERIFY",
                "clip",
                "Failed to read verified clip data",
            ));
        }
        Ok(n)
    }
}

#[cfg(test)]
mod expression_tests {
    use super::*;
    use alujo_time::PPQ;

    #[test]
    fn curve_clipped_attack_and_swing_preserve_notation() {
        let map = Project::default().tempo_map().unwrap();
        let mut n = Note {
            at: PPQ,
            ..Note::default()
        };
        n.expr.insert(
            "pitch".into(),
            vec![
                Point { at: 0, value: 0. },
                Point {
                    at: PPQ,
                    value: 12.,
                },
            ],
        );
        n.expr
            .insert("timing".into(), vec![Point { at: 0, value: 960. }]);
        n.expr
            .insert("humanise".into(), vec![Point { at: 0, value: -60. }]);
        assert_eq!(n.attack(), PPQ + 900);
        assert_eq!(n.at, PPQ);
        // The clip was trimmed halfway through the note.
        let curves = Expression::compile(&n, -PPQ / 2, &map, &mut 2)
            .unwrap()
            .unwrap();
        assert_eq!(curves.modulation(0), [6., 0., 0.]);
        assert_eq!(curves.modulation(24000), [12., 0., 0.]);
        assert!(Expression::compile(&n, 0, &map, &mut 1).is_err());
    }

    #[test]
    fn expression_changes_only_its_voice_and_matches_live() {
        let mut p = Project::default();
        p.tracks.insert("trk_a".into(), Track::default());
        p.clips.insert(
            "clp_a".into(),
            Clip {
                length: PPQ / 2,
                track: "trk_a".into(),
                content: "cnt_a".into(),
                ..Clip::default()
            },
        );
        p.contents.insert(
            "cnt_a".into(),
            Content {
                notes: [
                    ("not_a".into(), Note::default()),
                    (
                        "not_b".into(),
                        Note {
                            key: 67,
                            ..Note::default()
                        },
                    ),
                ]
                .into(),
                ..Content::default()
            },
        );
        let root = Path::new(".");
        let original = render(&p, root, false).unwrap().master;
        for lane in ["pitch", "timbre", "pressure"] {
            let mut voiced = p.clone();
            voiced
                .contents
                .get_mut("cnt_a")
                .unwrap()
                .notes
                .get_mut("not_a")
                .unwrap()
                .expr
                .insert(
                    lane.into(),
                    vec![Point {
                        at: PPQ / 8,
                        value: 1.,
                    }],
                );
            let changed = render(&voiced, root, false).unwrap().master;
            assert_eq!(original[..3000], changed[..3000]);
            assert_ne!(original[3100..3500], changed[3100..3500]);
            let mut live = Live::prepare(&voiced, root).unwrap();
            let mut pcm = vec![[0.; 2]; changed.len()];
            for part in pcm.chunks_mut(127) {
                live.pull(part);
            }
            assert!(pcm == changed);
            let silence_a = |mut song: Project| {
                song.contents
                    .get_mut("cnt_a")
                    .unwrap()
                    .notes
                    .get_mut("not_a")
                    .unwrap()
                    .mute = true;
                render(&song, root, false).unwrap().master
            };
            assert!(silence_a(voiced) == silence_a(p.clone()));
        }
    }
}
