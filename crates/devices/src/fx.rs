//! Per-insert state. Each processor accepts aligned stereo audio and detector
//! inputs. Delayed processors also delay their dry mix by exactly that latency.
use super::{Device, Stereo, dsp::*};
use alujo_dsp::math::wide::{clamp, cos, ln, max, min, pow, sin, tanh};
use std::{
    collections::VecDeque,
    f64::consts::{PI, TAU},
};

type Frame = [f64; 2];
fn peak(x: Frame) -> f64 {
    let [l, r] = x.map(abs);
    if l >= r || l.is_nan() { l } else { r }
}
fn gain_reduction(db_over: f64, slope: f64, knee: f64) -> f64 {
    if db_over <= -knee * 0.5 {
        0.
    } else if db_over >= knee * 0.5 {
        slope * db_over
    } else {
        let y = db_over + knee * 0.5;
        slope * y * y / (2. * knee)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum EqControl {
    Gain(usize),
    Frequency(usize),
    Q(usize),
    Shape(usize),
    Mix,
    Other,
}
impl EqControl {
    pub fn parse(name: &str) -> Self {
        if name == "mix" {
            return Self::Mix;
        }
        let Some((n, suffix)) = name.strip_prefix("band").and_then(|s| s.split_once('_')) else {
            return Self::Other;
        };
        let [index @ b'1'..=b'8'] = n.as_bytes() else {
            return Self::Other;
        };
        let i = (index - b'1') as usize;
        match suffix {
            "db" => Self::Gain(i),
            "hz" => Self::Frequency(i),
            "q" => Self::Q(i),
            "type" => Self::Shape(i),
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy)]
struct Band {
    level: f64,
    gain: f64,
    warped: f64,
    q: f64,
    shape: u8,
    coeff: Coeff,
    strength: f64,
    direct: f64,
    low: f64,
}
impl Band {
    fn new(freq: f64, rate: f64) -> Self {
        let warped = Coeff::warp(freq, rate);
        Self {
            level: 0.,
            gain: 1.,
            warped,
            q: 0.9,
            shape: 0,
            coeff: Coeff::warped(warped, 0.9),
            strength: 0.,
            direct: 1.,
            low: 0.,
        }
    }
    fn refresh(&mut self) {
        let a = self.gain;
        let g = self.warped;
        match self.shape {
            1 | 2 => {
                // Shift the pole pair by half the gain in log frequency
                // so the requested frequency lies at half the boost in dB.
                let lower = self.shape == 1;
                let root = a.sqrt();
                self.coeff = Coeff::warped(if lower { g / root } else { g * root }, self.q);
                self.direct = if lower { 1. } else { a * a };
                self.strength = (a - self.direct) / self.q;
                self.low = if lower { a * a - 1. } else { 1. - a * a };
            }
            _ => {
                self.coeff = Coeff::warped(g, self.q * a);
                self.strength = (a - 1. / a) / self.q;
            }
        }
    }
}

#[derive(Clone)]
struct Eq {
    bands: [Band; 8],
    active: u8,
}
impl Eq {
    fn new(d: &Device, rate: f64) -> Self {
        let mut eq = Self {
            bands: [60., 120., 250., 500., 1000., 2500., 5000., 11000.]
                .map(|hz| Band::new(hz, rate)),
            active: 0,
        };
        for (name, &value) in &d.params {
            eq.update(EqControl::parse(name), value, rate);
        }
        eq
    }
    fn update(&mut self, control: EqControl, value: f64, rate: f64) {
        use EqControl::*;
        let i = match control {
            Gain(i) | Frequency(i) | Q(i) | Shape(i) => i,
            _ => return,
        };
        let b = &mut self.bands[i];
        match control {
            Gain(_) => {
                if b.level == value {
                    return;
                }
                b.level = value;
                b.gain = db(value / 2.);
            }
            Frequency(_) => b.warped = Coeff::warp(value, rate),
            Q(_) => b.q = clamp(value, 0.1, 8.),
            Shape(_) => b.shape = value as u8,
            _ => return,
        }
        b.refresh();
        if b.strength == 0. && (!(1..=2).contains(&b.shape) || b.low == 0.) {
            self.active &= !(1 << i);
        } else {
            self.active |= 1 << i;
        }
    }
    fn process(&self, mut signal: Frame, filters: &mut [[Svf; 8]; 2]) -> Frame {
        let mut active = self.active;
        while active != 0 {
            let index = active.trailing_zeros() as usize;
            active &= active - 1;
            let b = &self.bands[index];
            for i in 0..2 {
                let x = signal[i];
                let (band, low) = filters[i][index].components(x, b.coeff);
                signal[i] = if matches!(b.shape, 1 | 2) {
                    b.direct * x + b.strength * band + b.low * low
                } else {
                    x + b.strength * band
                };
            }
        }
        signal
    }
}
#[derive(Clone)]
#[allow(clippy::large_enum_variant)] // Store EQ coefficients inline so edits need no boxed band array.
enum Params {
    Eq(Eq),
    Filter {
        freq: f64,
        coeff: Coeff,
        mode: u8,
        q: f64,
        follow: f64,
        slope: bool,
        drive: f64,
    },
    Compressor {
        threshold: f64,
        slope: f64,
        unity_below: f64,
        ln10: f64,
        rms_coeff: f64,
        knee: f64,
        makeup: f64,
        rms: bool,
        detector: Option<Coeff>,
    },
    Gate {
        threshold: f64,
        exit: f64,
        hold: usize,
        range: f64,
    },
    Limiter {
        ceiling: f64,
    },
    Delay {
        delay: f64,
        feedback: f64,
        ping: bool,
        cut: Coeff,
        drive: f64,
        depth: f64,
        speed: f64,
    },
    Reverb,
    Saturator {
        drive: f64,
        tone: Coeff,
        curve: u8,
    },
    Utility {
        width: f64,
        gain: Frame,
        mono: Option<Coeff>,
        dc: Option<Coeff>,
    },
}
#[derive(Clone)]
struct Config {
    kind: Params,
    attack: f64,
    release: f64,
    mix: f64,
}
impl Config {
    fn new(d: &Device, rate: f64, bpm: f64) -> Self {
        let p = |s: &str, init: f64| d.params.get(s).copied().unwrap_or(init);
        let freq = p("cutoff", 2000.);
        let q = p("resonance", 0.707);
        let threshold = p("threshold_db", -18.);
        let wet = match d.kind.as_str() {
            "delay" | "reverb" => 0.25,
            _ => 1.,
        };
        let kind = match d.kind.as_str() {
            "eq" => Params::Eq(Eq::new(d, rate)),
            "filter" => Params::Filter {
                freq,
                coeff: Coeff::new(freq, rate, q),
                mode: p("mode", 0.) as u8,
                q,
                follow: p("follow", 0.),
                slope: p("slope", 12.) >= 24.,
                drive: p("drive", 0.),
            },
            "compressor" => {
                let knee = max(0., p("knee_db", 3.));
                Params::Compressor {
                    threshold,
                    knee,
                    slope: 1. - 1. / max(1., p("ratio", 4.)),
                    // Keep the original log-domain test for all samples near
                    // the soft knee. Below it the target gain is exactly unity.
                    unity_below: db(threshold - knee * 0.5 - 0.001),
                    ln10: ln(10.),
                    rms_coeff: coeff(10., rate),
                    makeup: db(p("makeup_db", 0.)),
                    rms: p("rms", 0.) != 0.,
                    detector: (p("sidechain_hz", 0.) > 0.)
                        .then(|| Coeff::new(p("sidechain_hz", 0.), rate, 0.707)),
                }
            }
            "gate" => Params::Gate {
                threshold: db(threshold),
                exit: db(threshold - p("hysteresis_db", 3.)),
                hold: (p("hold_ms", 45.) * rate * 0.001) as usize,
                range: db(p("range_db", -72.)),
            },
            "limiter" => Params::Limiter {
                ceiling: db(p("ceiling_db", -1.)),
            },
            "delay" => Params::Delay {
                delay: if p("beats", 0.) > 0. {
                    p("beats", 0.) * 60. * rate / bpm
                } else {
                    p("delay_ms", 300.) * 0.001 * rate
                },
                feedback: clamp(p("feedback", 0.4), -0.995, 0.995),
                ping: p("ping_pong", 0.) != 0.,
                cut: Coeff::new(p("cutoff", 7000.), rate, 0.707),
                drive: p("drive", 0.),
                depth: p("mod_ms", 0.) * rate * 0.001,
                speed: TAU * p("mod_hz", 0.23) / rate,
            },
            "reverb" => Params::Reverb,
            "saturator" => Params::Saturator {
                drive: p("drive", 2.),
                tone: Coeff::new(p("tone", 15000.), rate, 0.707),
                curve: p("curve", 0.) as u8,
            },
            _ => {
                let b = balance(p("pan", 0.));
                Params::Utility {
                    width: p("width", 1.),
                    gain: [0, 1].map(|i| {
                        b[i] * db(p("gain_db", 0.))
                            * if p(
                                if i == 0 { "invert_l" } else { "invert_r" },
                                p("polarity", 0.),
                            ) > 0.
                            {
                                -1.
                            } else {
                                1.
                            }
                    }),
                    mono: (p("mono_hz", 0.) > 0.)
                        .then(|| Coeff::new(p("mono_hz", 0.), rate, 0.707)),
                    dc: (p("dc_hz", 0.) > 0.).then(|| Coeff::new(p("dc_hz", 0.), rate, 0.707)),
                }
            }
        };
        Self {
            kind,
            attack: coeff(p("attack_ms", 6.), rate),
            release: coeff(p("release_ms", 130.), rate),
            mix: clamp(p("mix", wet), 0., 1.),
        }
    }
}

/// Continuous fields move between control-rate endpoints. Booleans and
/// enum selectors change exactly at the endpoint. No trigonometry here.
trait Interpolate {
    fn step(&mut self, target: &Self, t: f64);
}
impl Interpolate for f64 {
    fn step(&mut self, b: &Self, t: f64) {
        *self = blend(*self, *b, t)
    }
}
impl Interpolate for Frame {
    fn step(&mut self, b: &Self, t: f64) {
        for i in 0..2 {
            self[i].step(&b[i], t)
        }
    }
}
impl Interpolate for Coeff {
    fn step(&mut self, b: &Self, t: f64) {
        self.interpolate(*b, t)
    }
}
impl Interpolate for Option<Coeff> {
    fn step(&mut self, b: &Self, t: f64) {
        if let (Some(a), Some(z)) = (self, b) {
            a.step(z, t)
        }
    }
}
impl Config {
    fn approach(&mut self, b: &Self, remaining: usize) {
        if remaining == 1 {
            self.clone_from(b);
            return;
        }
        let t = 1. / remaining as f64;
        self.attack.step(&b.attack, t);
        self.release.step(&b.release, t);
        self.mix.step(&b.mix, t);
        macro_rules! fields {
            ($kind:ident, $($name:ident:$other:ident),+) => {
                if let (Params::$kind{$($name,)+..},Params::$kind{$($name:$other,)+..})=(&mut self.kind,&b.kind){
                    $($name.step($other,t);)+
                    return
                }
            };
        }
        fields!(Filter,freq:b_freq,coeff:b_coeff,q:b_q,follow:b_follow,drive:b_drive);
        fields!(Compressor,threshold:b_thr,knee:b_knee,slope:b_slope,unity_below:b_unity,makeup:b_gain,detector:b_det);
        fields!(Gate,threshold:b_thr,exit:b_exit,range:b_range);
        fields!(Limiter,ceiling:b_ceil);
        fields!(Delay,delay:b_delay,feedback:b_fb,cut:b_cut,drive:b_drive,depth:b_depth,speed:b_speed);
        fields!(Saturator,drive:b_drive,tone:b_tone);
        fields!(Utility,width:b_width,gain:b_gain,mono:b_mono,dc:b_dc);
        if let (Params::Eq(a), Params::Eq(b)) = (&mut self.kind, &b.kind) {
            a.active |= b.active;
            let mut mask = a.active;
            while mask != 0 {
                let i = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let (a, b) = (&mut a.bands[i], &b.bands[i]);
                a.coeff.step(&b.coeff, t);
                a.strength.step(&b.strength, t);
                a.direct.step(&b.direct, t);
                a.low.step(&b.low, t);
            }
        }
    }
}
#[derive(Clone)]
struct Space {
    early: Delay,
    lines: [Delay; 16],
    low: [f64; 16],
    gains: [[f64; 2]; 16],
    rate: f64,
    depth: f64,
}
impl Space {
    fn new(d: &Device, rate: f64) -> Self {
        let p = |name: &str, v| d.params.get(name).copied().unwrap_or(v);
        let size = clamp(p("size", 1.), 0.2, 3.);
        let depth = clamp(p("mod_ms", 0.25), 0., 2.) * 0.001 * rate;
        let lengths = [
            1423., 1559., 1613., 1753., 1861., 2017., 2213., 2441., 2543., 2671., 2843., 2999.,
            3137., 3319., 3457., 3701.,
        ]
        .map(|n| n * size * rate / 48000.);
        let rt60 = p("decay_s", 1.6);
        let times = [rt60, p("high_decay_s", 0.6 * rt60)];
        Self {
            rate,
            early: Delay::new((0.04 * rate) as usize),
            depth,
            low: [0.; 16],
            lines: lengths.map(|n| Delay::new((n + depth + 2.) as usize)),
            gains: lengths.map(|n| times.map(|t| pow(0.001, n / (rate * clamp(t, 0.05, 60.))))),
        }
    }
    fn process(&mut self, x: Frame, time: usize) -> Frame {
        let mut out = [0, 1].map(|i| {
            0.5 * self.early.read(self.rate * (0.012 + i as f64 * 0.005), i)
                + 0.25 * self.early.read(self.rate * 0.029, 1 - i)
        });
        self.early.process(x.map(|v| v as f32));
        let taps: [f64; 16] = std::array::from_fn(|i| {
            let wobble =
                self.depth * (1. + sin(0.73 * i as f64 + 0.36 * TAU * time as f64 / self.rate));
            self.lines[i].read(self.lines[i].len() as f64 - 1. - wobble, 0)
        });
        let mean2 = taps.iter().sum::<f64>() / 8.;
        for (i, tap) in taps.into_iter().enumerate() {
            let y = tap - mean2;
            self.low[i] = clean(blend(self.low[i], y, 0.23));
            let [lo, hi] = self.gains[i];
            let feedback = lo * self.low[i] + hi * (y - self.low[i]);
            let sign = if i % 4 < 2 { 1. } else { -1. };
            self.lines[i].process([clean(feedback + sign * x[i % 2] * 0.32) as f32, 0.]);
            out[i % 2] += tap * sign * 0.27;
        }
        out
    }
}

/// Symmetric 33-tap windowed-sinc at four times the device rate. The two
/// passes together delay the saturated signal by eight base-rate samples.
#[derive(Clone)]
struct Oversample {
    taps: [f64; 33],
    up: [Frame; 33],
    down: [Frame; 33],
    pos: usize,
}
impl Default for Oversample {
    fn default() -> Self {
        let mut taps = std::array::from_fn(|i| {
            let x = i as f64 - 16.;
            let sinc = if x == 0. {
                0.25
            } else {
                sin(PI * x / 4.) / (PI * x)
            };
            sinc * (0.42 + 0.5 * cos(PI * x / 16.) + 0.08 * cos(PI * x / 8.))
        });
        let norm = taps.iter().sum::<f64>();
        for x in &mut taps {
            *x /= norm;
        }
        Self {
            taps,
            up: [[0.; 2]; 33],
            down: [[0.; 2]; 33],
            pos: 0,
        }
    }
}
impl Oversample {
    fn fir(&self, history: &[Frame; 33]) -> Frame {
        let mut out = [0.; 2];
        for (i, w) in self.taps.iter().enumerate() {
            let x = history[(self.pos + 33 - i) % 33];
            out[0] += x[0] * w;
            out[1] += x[1] * w;
        }
        out
    }
    fn process(&mut self, x: Frame, drive: f64, curve: u8) -> Frame {
        let mut out = [0.; 2];
        for phase in 0..4 {
            self.up[self.pos] = if phase == 0 {
                x.map(|v| v * 4.)
            } else {
                [0.; 2]
            };
            self.down[self.pos] = self.fir(&self.up).map(|v| {
                let y = v * drive;
                match curve {
                    1 => clamp(y, -1., 1.),
                    2 => y / (1. + abs(y)),
                    3 => sin(clamp(y, -PI, PI)),
                    _ => tanh(y),
                }
            });
            if phase == 0 {
                out = self.fir(&self.down);
            }
            self.pos = (self.pos + 1) % 33;
        }
        out
    }
}

#[derive(Clone)]
pub struct Fx {
    cfg: Config,
    target: Option<Box<Config>>,
    rate: f64,
    delay: Delay,
    wet: Delay,
    space: Option<Box<Space>>,
    oversampler: Option<Box<Oversample>>,
    hold: usize,
    level: f64,
    gain: f64,
    history: VecDeque<(usize, f64)>,
    filters: [[Svf; 8]; 2],
}
pub const EXTERNAL_FRAMES: usize = 128;
pub fn latency(d: &Device, rate: f64) -> usize {
    match d.kind.as_str() {
        "plugin" => EXTERNAL_FRAMES * (1 + usize::from(d.buffered)) + d.latency as usize,
        "compressor" | "gate" => {
            (0.5 + clamp(d.params.get("lookahead_ms").copied().unwrap_or(0.), 0., 10.)
                * 0.001
                * rate) as usize
        }
        "limiter" => (rate * 0.005 + 0.5) as usize,
        "saturator" => 8,
        _ => 0,
    }
}
impl Fx {
    pub fn new(d: &Device, rate: f64, bpm: f64) -> Self {
        let delay = Delay::new(latency(d, rate));
        let wet = if d.kind == "delay" {
            Delay::new(rate as usize * 4 + 2)
        } else {
            Delay::default()
        };
        Self {
            cfg: Config::new(d, rate, bpm),
            target: None,
            rate,
            delay,
            wet,
            space: (d.kind == "reverb").then(|| Box::new(Space::new(d, rate))),
            oversampler: (d.kind == "saturator").then(Box::default),
            hold: 0,
            level: 0.,
            gain: if d.kind == "gate" { 0. } else { 1. },
            filters: Default::default(),
            history: VecDeque::with_capacity(if d.kind == "limiter" {
                latency(d, rate) + 2
            } else {
                0
            }),
        }
    }
    /// The previous graph can still finish a crossfade. Copy into storage
    /// that was reserved by the new plan, without touching its coefficients.
    pub fn copy_state(&mut self, old: &Self) {
        self.delay.copy_state(&old.delay);
        self.wet.copy_state(&old.wet);
        self.hold = old.hold;
        self.gain = old.gain;
        self.level = old.level;
        self.filters = old.filters;
        self.history.clear();
        if self.history.capacity() >= old.history.len() {
            self.history.extend(old.history.iter().copied())
        }
        if let (Some(a), Some(b)) = (&mut self.space, &old.space) {
            a.early.copy_state(&b.early);
            a.low = b.low;
            for (dst, src) in a.lines.iter_mut().zip(&b.lines) {
                dst.copy_state(src)
            }
        }
        if let (Some(a), Some(b)) = (&mut self.oversampler, &old.oversampler) {
            **a = (**b).clone();
        }
    }
    /// Replicate an already configured insert on the compiler thread without
    /// recomputing coefficients. VecDeque::clone may omit unused capacity.
    pub fn checkpoint(&self) -> Self {
        let mut state = self.clone();
        state
            .history
            .reserve_exact(self.history.capacity() - state.history.len());
        state
    }
    /// Storage estimate for a bounded history of this exact insert.
    pub fn checkpoint_bytes(&self) -> usize {
        let space = self.space.as_ref().map_or(0, |s| {
            s.early.len() + s.lines.iter().map(Delay::len).sum::<usize>()
        });
        size_of::<Self>()
            + size_of::<Config>()
            + size_of::<Oversample>()
            + size_of::<Space>()
            + size_of::<Stereo>() * (self.delay.len() + self.wet.len() + space)
            + size_of::<(usize, f64)>() * self.history.capacity()
    }
    /// Restore a previously prepared instance of the same insert, including
    /// automation coefficients that transfer between different plans omits.
    pub fn restore_checkpoint(&mut self, old: &Self) {
        self.copy_state(old);
        self.cfg = old.cfg.clone();
        if let (Some(a), Some(b)) = (&mut self.target, &old.target) {
            **a = (**b).clone();
        }
    }
    pub fn enable_automation(&mut self) {
        self.target = Some(Box::new(self.cfg.clone()))
    }
    pub fn target(&mut self, d: &Device, bpm: f64) {
        **self.target.as_mut().unwrap() = Config::new(d, self.rate, bpm)
    }
    pub fn approach(&mut self, remaining: usize) {
        self.cfg
            .approach(self.target.as_deref().unwrap(), remaining)
    }
    #[cfg(test)]
    pub fn automate_eq(&mut self, control: EqControl, value: f64) {
        if let Params::Eq(eq) = &mut self.cfg.kind {
            if control == EqControl::Mix {
                self.cfg.mix = clamp(value, 0., 1.);
            } else {
                eq.update(control, value, self.rate);
            }
        }
    }
    pub fn configure(&mut self, d: &Device, bpm: f64) {
        self.cfg = Config::new(d, self.rate, bpm);
    }
    pub fn process(&mut self, input: Stereo, side: Stereo, time: usize) -> Stereo {
        let raw = input.map(f64::from);
        let dry = self.delay.process(input).map(f64::from);
        let mut side = side.map(f64::from);
        let f = &mut self.filters;
        let cfg = &self.cfg;
        let wet = match &cfg.kind {
            Params::Utility {
                width,
                gain,
                mono,
                dc,
            } => {
                let mid = (raw[0] + raw[1]) * 0.5;
                let mut side = (raw[0] - raw[1]) * 0.5 * width;
                if let Some(c) = mono {
                    side -= f[0][1].tick(side, *c, 0);
                }
                [0, 1].map(|i| {
                    let x = if i == 0 { mid + side } else { mid - side };
                    let x = if let Some(c) = dc {
                        f[i][0].tick(x, *c, 1)
                    } else {
                        x
                    };
                    x * gain[i]
                })
            }
            Params::Eq(eq) => eq.process(raw, f),
            Params::Filter {
                freq,
                coeff,
                mode,
                q,
                follow,
                slope,
                drive,
            } => {
                let mut c = *coeff;
                if *follow != 0. {
                    let detector = peak(side);
                    self.level = blend(
                        self.level,
                        detector,
                        if detector > self.level {
                            cfg.attack
                        } else {
                            cfg.release
                        },
                    );
                    c = Coeff::new(freq * pow(2., self.level * follow), self.rate, *q);
                }
                [0, 1].map(|i| {
                    let v = if *drive > 0. {
                        tanh(raw[i] * drive)
                    } else {
                        raw[i]
                    };
                    let x = f[i][0].tick(v, c, *mode);
                    if *slope { f[i][1].tick(x, c, *mode) } else { x }
                })
            }
            Params::Compressor {
                threshold,
                slope,
                unity_below,
                ln10,
                rms_coeff,
                knee,
                makeup,
                rms,
                detector,
            } => {
                if let Some(c) = detector {
                    for i in 0..2 {
                        side[i] = f[i][0].tick(side[i], *c, 1);
                    }
                }
                let level = if *rms {
                    self.level = clean(blend(
                        self.level,
                        (side[0] * side[0] + side[1] * side[1]) * 0.5,
                        *rms_coeff,
                    ));
                    self.level.sqrt()
                } else {
                    peak(side)
                };
                let target = if level < *unity_below && *unity_below > 1e-10 {
                    1.
                } else {
                    let over = 20. * ln(max(level, 1e-10)) / *ln10 - *threshold;
                    db(-gain_reduction(over, *slope, *knee))
                };
                self.gain = blend(
                    self.gain,
                    target,
                    if target < self.gain {
                        cfg.attack
                    } else {
                        cfg.release
                    },
                );
                dry.map(|x| x * self.gain * makeup)
            }
            Params::Gate {
                threshold,
                exit,
                hold,
                range,
            } => {
                let v = peak(side);
                if v >= *threshold || (self.hold > 0 && v >= *exit) {
                    self.hold = hold.saturating_add(1);
                }
                let target = if self.hold > 0 {
                    self.hold -= 1;
                    1.
                } else {
                    *range
                };
                self.gain = blend(
                    self.gain,
                    target,
                    if target > self.gain {
                        cfg.attack
                    } else {
                        cfg.release
                    },
                );
                dry.map(|v| v * self.gain)
            }
            Params::Limiter { ceiling } => {
                let now = peak(raw);
                while self.history.back().is_some_and(|&(_, v)| v <= now) {
                    self.history.pop_back();
                }
                self.history.push_back((time, now));
                while self
                    .history
                    .front()
                    .is_some_and(|&(i, _)| i + self.delay.len() < time)
                {
                    self.history.pop_front();
                }
                let limit = min(1., ceiling / max(1e-12, self.history[0].1));
                let release = if self.gain < 0.6 {
                    coeff(20., self.rate)
                } else {
                    cfg.release
                };
                self.gain = min(limit, blend(self.gain, 1., release));
                dry.map(|v| v * self.gain)
            }
            Params::Delay {
                delay,
                feedback,
                ping,
                cut,
                drive,
                depth,
                speed,
            } => {
                let offset = if *depth > 0. {
                    depth * sin(time as f64 * speed)
                } else {
                    0.
                };
                let echo = [0, 1].map(|i| self.wet.read(delay + offset, i));
                self.wet.process([0, 1].map(|i| {
                    let x = raw[i]
                        + feedback * f[i][0].tick(echo[if *ping { 1 - i } else { i }], *cut, 0);
                    if *drive > 0. {
                        tanh(x * drive) as f32
                    } else {
                        clean(x) as f32
                    }
                }));
                echo
            }
            Params::Reverb => self.space.as_mut().unwrap().process(raw, time),
            Params::Saturator { drive, tone, curve } => {
                let sat = self
                    .oversampler
                    .as_mut()
                    .unwrap()
                    .process(raw, *drive, *curve);
                [0, 1].map(|i| f[i][0].tick(sat[i], *tone, 0))
            }
        };
        [0, 1].map(|i| blend(dry[i], wet[i], cfg.mix) as f32)
    }
}

#[cfg(test)]
mod tests;
