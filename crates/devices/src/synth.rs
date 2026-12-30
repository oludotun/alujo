//! The bank is independent of project rate. Each level bounds cycles/sample.
use super::{Device, dsp::*};
use alujo_dsp::{
    math::wide::{clamp, exp2, floor, max, min, sin, tanh},
    random::philox,
};
use std::{
    f64::consts::{PI, TAU},
    sync::OnceLock,
};

const N: usize = 8192;
const LEVELS: usize = 28;
struct Table {
    max_step: f64,
    saw: Vec<f32>,
    tri: Vec<f32>,
}
struct Bank {
    sine: Vec<f32>,
    levels: Vec<Table>,
}
static BANK: OnceLock<Bank> = OnceLock::new();

fn bank() -> &'static Bank {
    BANK.get_or_init(|| {
        let sine: Vec<f32> = (0..N)
            .map(|i| sin(TAU * i as f64 / N as f64) as f32)
            .collect();
        let mut saw = vec![0.; N];
        let mut tri = vec![0.; N];
        let mut harmonic = 1;
        let mut levels = Vec::new();
        for level in 0..LEVELS {
            let limit = exp2(level as f64 / 3.) as usize;
            while harmonic <= limit {
                let k = harmonic as f64;
                for i in 0..N {
                    let x = sine[(i * harmonic) % N] as f64;
                    saw[i] += 2. / (PI * k) * x;
                    if harmonic % 2 == 1 {
                        let sign = if harmonic % 4 == 1 { 1. } else { -1. };
                        tri[i] += sign * 8. / (PI * PI * k * k) * x;
                    }
                }
                harmonic += 1;
            }
            levels.push(Table {
                max_step: 0.47 / limit as f64,
                saw: saw.iter().map(|&x| x as f32).collect(),
                tri: tri.iter().map(|&x| x as f32).collect(),
            });
        }
        Bank { sine, levels }
    })
}

#[inline]
fn lookup(table: &[f32], phase: f64) -> f64 {
    let table = &table[..N];
    let i = phase * N as f64;
    let k = i as u32 as usize;
    // Four-point cubic interpolation avoids the strong linear interpolation
    // images of low pitches with long harmonic series.
    let y0 = table[(k + N - 1) % N] as f64;
    let y1 = table[k % N] as f64;
    let y2 = table[(k + 1) % N] as f64;
    let y3 = table[(k + 2) % N] as f64;
    let t = i - k as f64;
    let a = 3. * (y1 - y2) - y0 + y3;
    let b = 2. * y0 - 5. * y1 + 4. * y2 - y3;
    y1 + 0.5 * t * ((a * t + b) * t + y2 - y0)
}

#[derive(Clone, Copy, Default)]
struct Osc {
    phase: f64,
    step: f64,
    vol: f64,
    pan: [f64; 2],
    width: f64,
    shape: u8,
    level: usize,
}
impl Osc {
    fn next(&mut self, bank: &Bank, ratio: f64) -> f64 {
        let step = self.step * ratio;
        self.phase += if step > 0.49 { 0.49 } else { step };
        if self.phase >= 1. {
            self.phase -= 1.;
        }
        if step > 0.49 {
            return 0.;
        }
        let wave = &bank.levels[self.level];
        let f = self.phase;
        self.vol
            * match self.shape {
                0 => lookup(&bank.sine, f),
                1 => 1.18 * lookup(&wave.saw, f),
                2 => {
                    let phase = f + self.width;
                    0.74 * (lookup(&wave.saw, f)
                        - lookup(&wave.saw, if phase >= 1. { phase - 1. } else { phase }))
                }
                _ => 1.18 * lookup(&wave.tri, f),
            }
    }
}

#[derive(Clone)]
struct Lfo {
    phase: f64,
    beats: f64,
    retrigger: bool,
    initial: f64,
    delta: f64,
    shape: u8,
    depth: f64,
    dest: u8,
}
impl Lfo {
    fn tick(&mut self, values: &mut [f64; 3]) {
        if self.depth != 0. {
            let x = match self.shape {
                0 => sin(self.phase * TAU),
                1 => 2. * self.phase - 1.,
                2 => {
                    if self.phase < 0.5 {
                        1.
                    } else {
                        -1.
                    }
                }
                _ => 1. - 4. * abs(self.phase - 0.5),
            };
            values[self.dest as usize] += x * self.depth;
            self.phase += self.delta;
            self.phase -= floor(self.phase);
        }
    }
}

#[derive(Clone, Copy)]
struct Controls {
    gain: f64,
    drive: f64,
    noise: f64,
    depth: f64,
    cutoff: f64,
    q: f64,
    coeff: Coeff,
    bend: f64,
}
#[derive(Clone)]
pub struct Voice {
    target: Option<(usize, Controls)>,
    oscillators: [Osc; 21],
    count: usize,
    centered: bool,
    bank: &'static Bank,
    amp: Adsr,
    filter_env: Adsr,
    filter: [[Svf; 2]; 2],
    mode: u8,
    passes: usize,
    cutoff: f64,
    key_factor: f64,
    gain: f64,
    original_tune: f64,
    bend: f64,
    filter_coeff: Coeff,
    filter_depth: f64,
    q: f64,
    amp_level: f64,
    env_level: f64,
    noise: f64,
    pink: bool,
    color: f64,
    random: u64,
    drive: f64,
    rate: f64,
    lfo: [Lfo; 2],
    glide: f64,
    ratio: f64,
    expression: [f64; 3],
}
// Only fixed internal control names reach this helper. Keep concatenation
// off the heap even for a new voice starting in an audio callback.
fn parameter<'a>(key: &'a mut [u8; 32], prefix: &str, name: &str) -> &'a str {
    let len = prefix.len() + name.len();
    key[..prefix.len()].copy_from_slice(prefix.as_bytes());
    key[prefix.len()..len].copy_from_slice(name.as_bytes());
    std::str::from_utf8(&key[..len]).unwrap()
}

pub fn prepare() {
    let _ = bank();
}

struct Factory {
    shape: f64,
    second: f64,
    cut: f64,
    attack: f64,
    decay: f64,
    sustain: f64,
    release: f64,
    sub: f64,
    timbre: f64,
    shift: f64,
    shade: f64,
    second_pitch: f64,
}
fn factory(preset: &str) -> Factory {
    let (flavour, base) = preset.split_once(' ').unwrap_or(("", preset));
    let (shape, second, cut, attack, decay, sustain, release, sub) = match base {
        "bass" => (1., 3., 1700., 5., 280., -2., 80., 0.15),
        "lead" => (1., 2., 5000., 8., 380., -2., 115., 0.),
        "pad" => (1., 3., 2700., 95., 430., -2., 620., 0.),
        "pluck" => (2., 0., 4800., 2., 350., -4., 95., 0.),
        "organ" => (0., 0., 6500., 15., 800., -2., 90., 0.),
        "bell" => (0., 0., 8500., 2., 450., -4., 570., 0.),
        "brass" => (1., 1., 3400., 50., 260., -2., 170., 0.),
        "string" => (1., 3., 3300., 85., 310., -2., 350., 0.),
        "flute" => (3., 0., 3900., 44., 500., -3., 230., 0.),
        _ => (3., 0., 4100., 6., 500., -3., 235., 0.),
    };
    let (timbre, shift, shade) = match flavour {
        "dark" => (0.52, 0., 0.10),
        "bright" => (2.0, 0., 0.31),
        "soft" => (0.8, 25., 0.11),
        _ => (1., 0., 0.20),
    };
    let second_pitch = match base {
        "organ" => 12.,
        "bell" => 19.,
        "lead" => 0.08,
        _ => 12.,
    };
    Factory {
        shape,
        second,
        cut,
        attack,
        decay,
        sustain,
        release,
        sub,
        timbre,
        shift,
        shade,
        second_pitch,
    }
}

/// Voice-specific initial values before device or automation overrides.
/// Called by the parameter editor, never during rendering.
pub fn synth_defaults(name: &str) -> super::Map<f64> {
    let Factory {
        shape,
        second,
        cut,
        attack,
        decay,
        sustain,
        release,
        sub,
        timbre,
        shift,
        shade,
        second_pitch,
    } = factory(name);
    let mut values: super::Map<f64> = [
        ("shape", shape),
        ("osc2_shape", second),
        ("cutoff", cut * timbre),
        ("attack_ms", attack + shift),
        ("decay_ms", decay),
        ("sustain_db", sustain),
        ("release_ms", release),
        ("filter_attack_ms", attack),
        ("filter_decay_ms", decay),
        ("filter_sustain_db", -12.),
        ("filter_release_ms", release),
        ("level", 1. - shade),
        ("osc2_level", shade),
        ("sub_level", sub),
        ("osc2_semitones", second_pitch),
        ("sub_semitones", -12.),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v))
    .collect();
    values.extend(
        super::patches::defaults(name)
            .iter()
            .map(|&(k, v)| (k.into(), v)),
    );
    values
}

impl Voice {
    pub fn new(
        patch: (&Device, &[crate::control::Curve]),
        rate: f64,
        bpm: f64,
        start: usize,
        pitch: f64,
        prev: Option<f64>,
        seed: u64,
    ) -> Self {
        let (d, automation) = patch;
        let preset = d.preset.as_deref().unwrap_or("keys");
        let defaults = super::patches::defaults(preset);
        let p = |name: &str, init: f64| {
            automation
                .iter()
                .rev()
                .find(|l| l.key == name)
                .map(|l| l.value(start))
                .or_else(|| d.params.get(name).copied())
                .or_else(|| defaults.iter().find(|(k, _)| *k == name).map(|&(_, v)| v))
                .unwrap_or(init)
        };
        let Factory {
            shape,
            second,
            cut,
            attack,
            decay,
            sustain,
            release,
            sub,
            timbre,
            shift,
            shade,
            second_pitch,
        } = factory(preset);
        let bank = bank();
        let amp = Adsr::new(
            rate,
            p("attack_ms", attack + shift),
            p("decay_ms", decay),
            p("sustain_db", sustain),
            p("release_ms", release),
        );
        let filter_env = Adsr::new(
            rate,
            p("filter_attack_ms", attack),
            p("filter_decay_ms", decay),
            p("filter_sustain_db", -12.),
            p("filter_release_ms", release),
        );
        let lfo = ["lfo1_", "lfo2_"].map(|prefix| {
            let get = |name: &str, init| {
                let mut key = [0u8; 32];
                p(parameter(&mut key, prefix, name), init)
            };
            let beats = get("beats", 0.);
            let delta = if beats > 0. {
                bpm / 60. / beats
            } else {
                get("hz", 4.)
            } / rate;
            let phase = get("phase", 0.)
                + if get("retrigger", 1.) == 0. {
                    delta * start as f64
                } else {
                    0.
                };
            Lfo {
                beats,
                retrigger: get("retrigger", 1.) != 0.,
                initial: get("phase", 0.),
                phase: phase - floor(phase),
                delta,
                shape: get("shape", 0.) as u8,
                depth: get("depth", 0.),
                dest: clamp(get("dest", 0.), 0., 2.) as u8,
            }
        });
        let unison = clamp(p("unison", 1.), 1., 7.) as usize;
        let glide = p("glide_ms", 0.);
        let ratio = if glide > 0. {
            exp2((prev.unwrap_or(pitch) - pitch) / 12.)
        } else {
            1.
        };
        let margin = max(1., ratio)
            * exp2(
                lfo.iter()
                    .filter(|m| m.dest == 0)
                    .map(|m| abs(m.depth))
                    .sum::<f64>()
                    / 12.,
            );
        let mut oscillators = [Osc::default(); 21];
        let mut count = 0;
        for index in 0..unison {
            let pos = if unison == 1 {
                0.
            } else {
                2. * index as f64 / (unison - 1) as f64 - 1.
            };
            let a = p("level", 1. - shade);
            let b = p("osc2_level", shade);
            for (name, shape, level, offset) in [
                ("", shape, a, 0.),
                ("osc2_", second, b, second_pitch),
                ("sub_", 0., p("sub_level", sub), -12.),
            ] {
                if level == 0. {
                    continue;
                }
                let get = |s: &str, v| {
                    let mut key = [0u8; 32];
                    p(parameter(&mut key, name, s), v)
                };
                let tune = get("semitones", offset)
                    + get("octave", 0.) * 12.
                    + (get("cents", 0.) + p("detune", 9.) * pos) / 100.;
                let step = 440. * exp2((pitch - 69. + p("tune", 0.) + tune) / 12.) / rate;
                oscillators[count] = Osc {
                    step,
                    phase: 0.,
                    vol: level / unison as f64,
                    pan: balance(pos * p("width", 0.65)),
                    width: clamp(get("pulse_width", 0.5), 0.02, 0.98),
                    shape: get("shape", shape) as u8,
                    level: bank
                        .levels
                        .partition_point(|x| x.max_step >= step * margin)
                        .saturating_sub(1),
                };
                count += 1;
            }
        }
        let key_factor = exp2((pitch - 60.) * p("key_follow", 0.35) / 12.);
        let cutoff = p("cutoff", cut * timbre) * key_factor;
        let q = p("resonance", 0.707);
        Self {
            target: None,
            centered: unison == 1,
            oscillators,
            count,
            bank,
            amp,
            filter_env,
            filter: Default::default(),
            mode: p("mode", 0.) as u8,
            passes: if p("slope", 12.) >= 24. { 2 } else { 1 },
            cutoff,
            key_factor,
            gain: db(p("gain_db", 0.)),
            original_tune: p("tune", 0.),
            bend: 1.,
            filter_coeff: Coeff::new(cutoff, rate, q),
            filter_depth: p("filter_depth", 0.),
            q,
            amp_level: 0.,
            env_level: 0.,
            noise: p("noise", 0.),
            pink: p("pink", 0.) != 0.,
            color: 0.,
            random: seed,
            drive: p("drive", 0.),
            rate,
            lfo,
            glide: coeff(glide, rate),
            ratio,
            expression: [0.; 3],
        }
    }
    /// Seek without synthesizing the skipped prefix. Pitch automation and
    /// modulation history are approximated by the onset frequency. Filter
    /// and noise memory warm up during the four-bar preroll.
    pub fn chase(&mut self, age: usize) {
        self.amp_level = self.amp.held(age);
        self.env_level = self.filter_env.held(age);
        let n = age as f64;
        let decay = alujo_dsp::math::wide::pow(1. - self.glide, n);
        let integrated = if self.glide > 0. {
            n + (self.ratio - 1.) * (1. - self.glide) * (1. - decay) / self.glide
        } else {
            self.ratio * n
        };
        self.ratio = 1. + (self.ratio - 1.) * decay;
        for osc in &mut self.oscillators[..self.count] {
            let phase = min(osc.step, 0.49) * integrated;
            osc.phase = phase - floor(phase);
        }
        for lfo in &mut self.lfo {
            lfo.phase += lfo.delta * n;
            lfo.phase -= floor(lfo.phase);
        }
    }

    /// Continuous destinations. Structural parameters like shape and
    /// unison are sampled at the next note, so active voices never restart.
    pub fn automate(&mut self, key: &str, value: f64) {
        match key {
            "gain_db" => self.gain = db(value),
            "drive" => self.drive = value,
            "noise" => self.noise = value,
            "filter_depth" => self.filter_depth = value,
            "cutoff" => self.cutoff = value * self.key_factor,
            "resonance" => self.q = value,
            "tune" => {
                self.bend = exp2((value - self.original_tune) / 12.);
                for osc in &mut self.oscillators[..self.count] {
                    osc.level = self
                        .bank
                        .levels
                        .partition_point(|x| {
                            x.max_step >= osc.step * self.bend * exp2(self.expression[0] / 12.)
                        })
                        .saturating_sub(1);
                }
            }
            _ => return,
        }
        self.filter_coeff = Coeff::new(self.cutoff * exp2(self.expression[1]), self.rate, self.q);
    }
    /// Keep the phase tied to the integrated musical clock through held
    /// notes, ramps, transport seeks, and tempo steps within a note.
    pub fn sync(&mut self, clock: &crate::control::TempoClock, start: usize, time: usize) {
        if !clock.dynamic() {
            return;
        }
        for m in &mut self.lfo {
            if m.beats > 0. && m.depth != 0. {
                let now = clock.beats(time);
                let origin = if m.retrigger { clock.beats(start) } else { 0. };
                let phase = m.initial + (now - origin) / m.beats;
                m.phase = phase - floor(phase);
                let n = 16 - time % 16;
                m.delta = (clock.beats(time + n) - now) / (n as f64 * m.beats)
            }
        }
    }
    fn controls(&self) -> Controls {
        Controls {
            gain: self.gain,
            drive: self.drive,
            noise: self.noise,
            depth: self.filter_depth,
            cutoff: self.cutoff,
            q: self.q,
            coeff: self.filter_coeff,
            bend: self.bend,
        }
    }
    fn restore(&mut self, v: Controls) {
        self.gain = v.gain;
        self.drive = v.drive;
        self.noise = v.noise;
        self.filter_depth = v.depth;
        self.cutoff = v.cutoff;
        self.q = v.q;
        self.filter_coeff = v.coeff;
        self.bend = v.bend;
    }
    pub fn interpolate(&mut self, frame: usize, lanes: &[crate::control::Curve]) {
        if lanes.is_empty() {
            return;
        }
        if let Some((end, target)) = self.target {
            if frame < end {
                let t = 1. / (end - frame + 1) as f64;
                self.gain = blend(self.gain, target.gain, t);
                self.drive = blend(self.drive, target.drive, t);
                self.noise = blend(self.noise, target.noise, t);
                self.filter_depth = blend(self.filter_depth, target.depth, t);
                self.cutoff = blend(self.cutoff, target.cutoff, t);
                self.q = blend(self.q, target.q, t);
                self.bend = blend(self.bend, target.bend, t);
                self.filter_coeff.interpolate(target.coeff, t);
                return;
            }
            self.restore(target);
        }
        let current = self.controls();
        let end = crate::control::horizon(lanes, frame);
        for lane in lanes {
            self.automate(&lane.key, lane.value(end))
        }
        self.target = Some((end, self.controls()));
        self.restore(current);
    }
    pub fn level(&self) -> f64 {
        self.amp_level
    }
    pub fn express(&mut self, values: [f64; 3]) {
        if self.expression[0] != values[0] {
            let ratio = self.bend * exp2(values[0] / 12.);
            for osc in &mut self.oscillators[..self.count] {
                osc.level = self
                    .bank
                    .levels
                    .partition_point(|x| x.max_step >= osc.step * ratio)
                    .saturating_sub(1);
            }
        }
        if values[1] == 0. && self.expression[1] != 0. {
            self.filter_coeff = Coeff::new(self.cutoff, self.rate, self.q);
        }
        self.expression = values;
    }

    pub fn tick(&mut self, age: usize, released: bool) -> [f64; 2] {
        let amp = self.amp.tick(&mut self.amp_level, age, released);
        let mut mods = self.expression;
        for m in &mut self.lfo {
            m.tick(&mut mods);
        }
        if self.filter_depth != 0. {
            mods[1] += self.filter_env.tick(&mut self.env_level, age, released) * self.filter_depth;
        }
        if age.is_multiple_of(16)
            && (self.expression[1] != 0.
                || self.filter_depth != 0.
                || self.lfo.iter().any(|l| l.dest == 1 && l.depth != 0.))
        {
            self.filter_coeff = Coeff::new(self.cutoff * exp2(mods[1]), self.rate, self.q);
        }
        let noise = if self.noise > 0. {
            let random = philox(
                self.random as u32,
                (self.random >> 32) as u32,
                age as u64,
                0,
            )[0] as i32 as f64
                / 2147483648.;
            self.color = 0.94 * self.color + 0.19 * random;
            self.noise * if self.pink { self.color } else { random }
        } else {
            0.
        };
        let mut out = [noise; 2];
        self.ratio = blend(self.ratio, 1., self.glide);
        let ratio = if mods[0] == 0. {
            self.ratio
        } else {
            self.ratio * exp2(mods[0] / 12.)
        };
        let modulation = 1. + mods[2];
        let gain = 0.28 * amp * (if modulation < 0. { 0. } else { modulation }) * self.gain;
        let oscillators = &mut self.oscillators[..self.count];
        let ratio = ratio * self.bend;
        // One unison voice always starts centered. A voice's unison count
        // cannot change after note-on, so both channels have identical state.
        if self.centered {
            let mut sample = noise;
            for osc in oscillators {
                sample += osc.next(self.bank, ratio);
            }
            if self.drive > 0. {
                sample = tanh(sample * self.drive);
            }
            for filter in &mut self.filter[0][..self.passes] {
                sample = filter.tick(sample, self.filter_coeff, self.mode);
            }
            return [sample * gain; 2];
        }
        for osc in oscillators {
            let y = osc.next(self.bank, ratio);
            out[0] += y * osc.pan[0];
            out[1] += y * osc.pan[1];
        }
        for (c, x) in out.iter_mut().enumerate() {
            if self.drive > 0. {
                *x = tanh(*x * self.drive);
            }
            for filter in &mut self.filter[c][..self.passes] {
                *x = filter.tick(*x, self.filter_coeff, self.mode);
            }
            *x *= gain;
        }
        out
    }
}

#[test]
fn alias_rejection_through_c7() {
    use alujo_dsp::math::wide::ln;
    // Bin-centred tones let us remove only the harmonic bins. All remaining
    // energy counts against the oscillator, including table interpolation.
    const FRAMES: usize = 16_384;
    let mut fft = vec![[0.; 2]; FRAMES];
    let mut worst = 0.;
    for midi in 24..=96 {
        let hz = 440. * exp2((midi as f64 - 69.) / 12.);
        let bin = (hz * FRAMES as f64 / 48000. + 0.5) as usize;
        let step = bin as f64 / FRAMES as f64;
        let bank = bank();
        let level = bank
            .levels
            .partition_point(|x| x.max_step >= step)
            .saturating_sub(1);
        for shape in 0..=3 {
            let mut osc = Osc {
                phase: 0.0000321,
                step,
                vol: 1.,
                pan: [1.; 2],
                width: 0.41,
                shape,
                level,
            };
            for x in &mut fft {
                *x = [osc.next(bank, 1.), 0.];
            }
            crate::audio::fft(&mut fft, false).unwrap();
            let mut signal = 0.;
            let mut error = 0.;
            for (i, &[re, im]) in fft.iter().enumerate().take(FRAMES / 2 + 1) {
                let power = re * re + im * im;
                if i != 0 && i % bin == 0 {
                    signal += power;
                } else {
                    error += power;
                }
            }
            assert!(signal > 1.);
            worst = max(worst, error / signal);
        }
    }
    println!(
        "Worst non-harmonic energy {:.3} dB",
        10. * ln(worst) / ln(10.)
    );
    assert!(worst < 1e-8);
}
