use crate::{
    BLOCK,
    score::{BASS, DRUMS, Event},
};
use alujo_dsp::{
    math::wide::{exp, exp2, max, sin, tan, tanh},
    random::philox,
    simd::Backend,
};
use std::f64::consts::{PI, TAU};

fn flush(x: f64) -> f64 {
    if x > -1e-20 && x < 1e-20 { 0. } else { x }
}
fn advance(x: &mut f64, step: f64) {
    *x += step;
    if *x >= 1. {
        *x -= 1.;
    }
}

/// Six generated one-shots at a fixed source rate. No external sample assets.
pub fn sample(drum: usize) -> Vec<f32> {
    (0..12000)
        .map(|i| {
            let t = i as f64 / 48000.;
            let noise = philox(19, drum as u32, i, 0)[0] as i32 as f64 / 2147483648.;
            let tone = match drum {
                0 => sin(TAU * (48. * t + 2.8 * (1. - exp(-50. * t)))),
                1 => 0.5 * sin(TAU * 181. * t) + 0.5 * noise,
                2 => noise,
                3 => sin(TAU * 392. * t) * sin(TAU * 527. * t),
                4 => sin(TAU * 117. * t),
                _ => noise * if i % 900 < 400 { 1. } else { 0.2 },
            };
            (tone * exp(-t * [20., 33., 98., 43., 26., 39.][drum])) as f32
        })
        .collect()
}

#[derive(Debug, Default)]
pub struct Voice {
    phase: f64,
    other: f64,
    step: f64,
    target: f64,
    env: f64,
    level: f64,
    off: usize,
    pos: f64,
    next: usize,
}

pub struct Rates {
    dt: f64,
    attack: f64,
    release: f64,
    glide: f64,
}

impl Rates {
    pub fn new(rate: u32) -> Self {
        let dt = 1. / rate as f64;
        Self {
            dt,
            attack: 1. - exp(-380. * dt),
            release: exp(-26. * dt),
            glide: 1. - exp(-45. * dt),
        }
    }
}

impl Voice {
    pub fn process(
        &mut self,
        id: usize,
        rates: &Rates,
        start: usize,
        events: &[Event],
        samples: &[f32],
        chunk: &mut [f32; BLOCK],
    ) {
        let v = self;
        let Rates {
            dt,
            attack,
            release,
            glide,
        } = *rates;
        chunk.fill(0.);
        if id >= DRUMS
            && (v.next == 0 || v.pos as usize + 1 >= samples.len())
            && events.get(v.next).is_none_or(|e| e.at >= start + BLOCK)
        {
            return;
        }
        for (offset, x) in chunk.iter_mut().enumerate() {
            let frame = start + offset;
            while let Some(note) = events.get(v.next).filter(|e| e.at <= frame) {
                v.next += 1;
                v.level = note.velocity;
                v.off = note.release;
                v.target = note.speed
                    * dt
                    * if id == BASS {
                        55.
                    } else if id < DRUMS {
                        220.
                    } else {
                        48000.
                    };
                if id != BASS || v.step == 0. {
                    v.step = v.target;
                }
                v.pos = 0.;
            }
            if v.next == 0 {
                continue;
            }
            if id >= DRUMS {
                let index = v.pos as usize;
                if index + 1 < samples.len() {
                    let a = samples[index] as f64;
                    *x = ((a + (samples[index + 1] as f64 - a) * (v.pos - index as f64)) * v.level)
                        as f32;
                    v.pos += v.step;
                }
                continue;
            }
            if frame < v.off {
                v.env += (v.level - v.env) * attack;
            } else {
                v.env *= release;
            }
            if id == BASS {
                v.step += (v.target - v.step) * glide;
                *x = ((1. - 4. * max(v.phase - 0.5, 0.5 - v.phase)) * v.env) as f32;
            } else {
                *x = ((v.phase + v.other - 1.) * v.env) as f32;
                advance(&mut v.other, v.step * 1.0031);
            }
            advance(&mut v.phase, v.step);
        }
        v.env = flush(v.env);
    }
}

#[derive(Debug, Default)]
pub struct Strip {
    filter: f64,
    detector: f64,
    kick_delay: f64,
}
impl Strip {
    pub fn process(
        &mut self,
        rate: f64,
        start: usize,
        lead: &mut [f32],
        bass: &mut [f32],
        kick: &[f32],
    ) {
        // One-pole TPT low-pass. The detector has one frame of latency.
        let cutoff = 350. * exp2(2. + 1.9 * sin(TAU * start as f64 / (rate * 7.)));
        let g = tan(PI * cutoff / rate);
        let a = g / (1. + g);
        let decay = exp(-12. / rate);
        for ((l, b), &k) in lead.iter_mut().zip(bass).zip(kick) {
            let diff = (*l as f64 - self.filter) * a;
            *l = tanh((self.filter + diff) * 1.35) as f32;
            self.filter += 2. * diff;
            self.detector = max(self.detector * decay, self.kick_delay);
            self.kick_delay = max(k as f64, -(k as f64));
            let compression = max(1., self.detector / 0.085);
            *b = (*b as f64 / compression.sqrt()) as f32;
        }
        self.filter = flush(self.filter);
        self.detector = flush(self.detector);
    }
}

#[derive(Debug)]
pub struct Reverb {
    lines: [Vec<f64>; 8],
    pos: [usize; 8],
    rate: f64,
}
impl Reverb {
    pub fn new(rate: u32) -> Self {
        Self {
            lines: [1423, 1559, 1613, 1753, 1861, 2017, 2213, 2441]
                .map(|n| vec![0.; n * rate as usize / 48000]),
            pos: [0; 8],
            rate: rate as f64,
        }
    }
    pub fn process(
        &mut self,
        start: usize,
        input: &[f32; BLOCK],
        out: &mut [[f32; 2]; BLOCK],
        backend: Backend,
    ) {
        // Even the shortest delay at 8 kHz exceeds a block. All reads for
        // this block therefore precede any feedback that could affect them.
        let mut taps = [[0.; BLOCK]; 8];
        let mut sum = [-0.0; BLOCK];
        for (i, row) in taps.iter_mut().enumerate() {
            let frac = 0.5 + 0.45 * sin(i as f64 + TAU * 0.29 * start as f64 / self.rate);
            let p = self.pos[i];
            let line = &self.lines[i];
            if p + BLOCK < line.len() {
                let src = &line[p..=p + BLOCK];
                for j in 0..BLOCK {
                    row[j] = src[j] + (src[j + 1] - src[j]) * frac;
                }
            } else {
                for j in 0..BLOCK {
                    let x = line[(p + j) % line.len()];
                    row[j] = x + (line[(p + j + 1) % line.len()] - x) * frac;
                }
            }
            for j in 0..BLOCK {
                sum[j] += row[j];
            }
        }
        for (i, line) in self.lines.iter_mut().enumerate() {
            let p = self.pos[i];
            let (head, tail) = line.split_at_mut(p);
            let first = tail.len().min(BLOCK);
            let update =
                |j: usize| flush(0.76 * (taps[i][j] - sum[j] * 0.25) + input[j] as f64 * 0.16);
            for (j, x) in tail[..first].iter_mut().enumerate() {
                *x = update(j);
            }
            for (j, x) in head[..BLOCK - first].iter_mut().enumerate() {
                *x = update(first + j);
            }
            self.pos[i] = (p + BLOCK) % line.len();
        }
        backend.stereo_return(&taps, out);
    }
}
