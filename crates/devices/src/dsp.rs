//! Scalar primitives shared by the instrument and insert paths.
use alujo_dsp::Stereo;
use alujo_dsp::math::wide::{clamp, cos, exp, max, min, pow, sin, tan};
use std::f64::consts::{FRAC_PI_2, PI};

pub fn db(d: f64) -> f64 {
    pow(10., d / 20.)
}
pub fn abs(v: f64) -> f64 {
    f64::from_bits(v.to_bits() & !(1 << 63))
}
pub fn clean(v: f64) -> f64 {
    if abs(v) < 1e-20 { 0. } else { v }
}
pub fn coeff(ms: f64, rate: f64) -> f64 {
    if ms <= 0. {
        1.
    } else {
        1. - exp(-1000. / (ms * rate))
    }
}
pub fn balance(pan: f64) -> [f64; 2] {
    let p = clamp(pan, -1., 1.);
    [cos(max(0., p) * FRAC_PI_2), cos(min(0., p) * FRAC_PI_2)]
}
pub fn blend(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[derive(Default, Clone, Copy)]
pub struct Svf {
    ic1: f64,
    ic2: f64,
}
#[derive(Clone, Copy)]
pub struct Coeff {
    a: f64,
    b: f64,
    c: f64,
    k: f64,
}
impl Coeff {
    pub fn new(freq: f64, rate: f64, q: f64) -> Self {
        Self::warped(Self::warp(freq, rate), q)
    }
    pub fn interpolate(&mut self, target: Self, t: f64) {
        self.a = blend(self.a, target.a, t);
        self.b = blend(self.b, target.b, t);
        self.c = blend(self.c, target.c, t);
        self.k = blend(self.k, target.k, t);
    }
    pub fn warp(freq: f64, rate: f64) -> f64 {
        tan(PI * clamp(freq / rate, 0.00001, 0.499))
    }
    pub fn warped(g: f64, q: f64) -> Self {
        let k = 1. / clamp(q, 0.1, 30.);
        let a = 1. / (1. + g * (g + k));
        Self {
            a,
            b: g * a,
            c: g * g * a,
            k,
        }
    }
}
impl Svf {
    /// Trapezoidal integrator, solved algebraically for the current input.
    pub fn components(&mut self, x: f64, coeff: Coeff) -> (f64, f64) {
        let z = x - self.ic2;
        let band = coeff.a * self.ic1 + coeff.b * z;
        let low = self.ic2 + coeff.b * self.ic1 + coeff.c * z;
        self.ic1 = clean(2. * band - self.ic1);
        self.ic2 = clean(2. * low - self.ic2);
        (band, low)
    }
    pub fn tick(&mut self, x: f64, coeff: Coeff, mode: u8) -> f64 {
        let (band, low) = self.components(x, coeff);
        match mode {
            1 => x - coeff.k * band - low,
            2 => band,
            3 => x - coeff.k * band,
            _ => low,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Adsr {
    attack: f64,
    decay: f64,
    sustain: f64,
    release: f64,
    turn: usize,
}
impl Adsr {
    pub fn new(rate: f64, a: f64, d: f64, s: f64, r: f64) -> Self {
        Self {
            attack: coeff(a / 5., rate),
            decay: coeff(d / 5., rate),
            sustain: db(s),
            release: coeff(r / 7., rate),
            turn: (rate * a * 0.001) as usize,
        }
    }
    /// Closed form of the held attack/decay recurrence immediately before
    /// the first chased sample. The usual tick performs the next transition.
    pub fn held(self, age: usize) -> f64 {
        if age <= self.turn {
            1. - pow(1. - self.attack, age as f64)
        } else {
            self.sustain + (1. - self.sustain) * pow(1. - self.decay, (age - self.turn) as f64)
        }
    }
    pub fn tick(self, state: &mut f64, age: usize, released: bool) -> f64 {
        let (target, factor) = if released {
            (0., self.release)
        } else if age < self.turn {
            (1., self.attack)
        } else {
            if age == self.turn {
                *state = 1.;
            }
            (self.sustain, self.decay)
        };
        *state = clean(blend(*state, target, factor));
        *state
    }
}

/// A fixed integer delay. Reading precedes overwriting, including at wrap.
#[derive(Clone, Default)]
pub struct Delay {
    memory: Vec<Stereo>,
    pos: usize,
}
impl Delay {
    pub fn new(n: usize) -> Self {
        Self {
            memory: vec![[0.; 2]; n],
            pos: 0,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.memory.is_empty()
    }
    pub fn len(&self) -> usize {
        self.memory.len()
    }
    pub fn copy_state(&mut self, other: &Self) {
        if self.memory.len() == other.memory.len() {
            self.memory.copy_from_slice(&other.memory);
            self.pos = other.pos;
        }
    }
    pub fn process(&mut self, x: Stereo) -> Stereo {
        if self.memory.is_empty() {
            return x;
        }
        let v = std::mem::replace(&mut self.memory[self.pos], x);
        self.pos = (self.pos + 1) % self.memory.len();
        v
    }
    pub fn read(&self, samples: f64, ch: usize) -> f64 {
        let len = self.len();
        let d = clamp(samples, 1., (len - 1) as f64);
        let a = (self.pos + len - d as usize) % len;
        let b = (a + len - 1) % len;
        blend(
            self.memory[a][ch] as f64,
            self.memory[b][ch] as f64,
            d - d as usize as f64,
        )
    }
}

/// Interpolate a fractional sample position. The central 16 taps retain
/// unity DC gain even at region boundaries. Loop wrap applies to every tap.
pub fn sinc(
    pcm: &[Stereo],
    pos: f64,
    step: f64,
    looped: Option<(usize, usize)>,
    wrapped: bool,
) -> [f64; 2] {
    sinc_with(pos, step, looped, wrapped, |i| pcm.get(i).copied())
}

pub fn sinc_with(
    pos: f64,
    step: f64,
    looped: Option<(usize, usize)>,
    wrapped: bool,
    mut sample: impl FnMut(usize) -> Option<Stereo>,
) -> [f64; 2] {
    let mut mix = [0.; 2];
    let mut sum = 0.;
    let cutoff = min(1., 1. / step);
    for offset in -7isize..=8 {
        let mut index = pos as isize + offset;
        let x = index as f64 - pos;
        let a = PI * x * cutoff;
        let w = if a == 0. { 1. } else { sin(a) / a } * (0.5 + 0.5 * cos(PI * x / 8.));
        if let Some((lo, hi)) = looped
            && lo < hi
            && (index >= hi as isize || wrapped && index < lo as isize)
        {
            index = lo as isize + (index - lo as isize).rem_euclid((hi - lo) as isize);
        }
        if let Some(v) = sample(index as usize) {
            mix[0] += v[0] as f64 * w;
            mix[1] += v[1] as f64 * w;
            sum += w;
        }
    }
    if abs(sum) < 1e-12 {
        [0.; 2]
    } else {
        mix.map(|v| v / sum)
    }
}
