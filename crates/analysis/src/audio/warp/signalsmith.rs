//! Stereo, offline port of Signalsmith Stretch 1.4.0 (MIT).
//! Copyright (c) 2022 Geraint Luff / Signalsmith Audio Ltd.
//! Modified STFT window derived from Signalsmith Linear 0.6.4 (MIT).
//! Copyright (c) 2025 Signalsmith Audio. See ../../../../analysis/notices.
//!
//! The scheduler is Alujo's. It walks the whole marker map with one set of
//! prediction states, using the same prepared PCM for playback and export.
use super::super::spectrum::Plan;
use super::{PI, Stereo, TAU, Warp, cos, floor, max, sin};
use alujo_dsp::math::wide::{exp2, min};
use alujo_dsp::random::philox;

const FLOOR: f64 = 1e-15;
#[derive(Clone, Copy, Default)]
struct Z(f64, f64);
impl Z {
    fn mul(self, b: Self) -> Self {
        Self(self.0 * b.0 - self.1 * b.1, self.0 * b.1 + self.1 * b.0)
    }
    fn conj(self) -> Self {
        Self(self.0, -self.1)
    }
    fn scale(self, x: f64) -> Self {
        Self(self.0 * x, self.1 * x)
    }
    fn add(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1)
    }
    fn norm(self) -> f64 {
        self.0 * self.0 + self.1 * self.1
    }
}
fn interpolate<T: Default + Copy>(bins: &[T], at: f64) -> (T, T, f64) {
    let i = floor(at);
    let get = |j: isize| bins.get(j as usize).copied().unwrap_or_default();
    (get(i as isize), get(i as isize + 1), at - i)
}
fn sample(bins: &[Z], at: f64) -> Z {
    let (x, y, t) = interpolate(bins, at);
    Z(x.0 + (y.0 - x.0) * t, x.1 + (y.1 - x.1) * t)
}
fn energy(bins: &[f64], at: f64) -> f64 {
    let (x, y, t) = interpolate(bins, at);
    x + (y - x) * t
}
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term, mut m) = (0., 1., 0.);
    while term > 1e-4 {
        sum += term;
        m += 1.;
        term *= x * x / (4. * m * m);
    }
    sum
}
struct Transform {
    fft: Plan,
    scratch: Vec<[f64; 2]>,
    window: Vec<Z>,
    rotations: Vec<Z>,
}
impl Transform {
    fn new(n: usize) -> Self {
        let hop = n / 4;
        let width = 4. + 8. / 49.;
        let beta = PI * f64::sqrt(width * width * 0.25 - 1.);
        let mut win: Vec<_> = (0..n)
            .map(|i| {
                let r = 2. * i as f64 / n as f64 - 1.;
                bessel(beta * (1. - r * r).sqrt()) / bessel(beta)
            })
            .collect();
        for i in 0..hop {
            let sum = win[i..].iter().step_by(hop).map(|v| v * v).sum::<f64>();
            for v in win[i..].iter_mut().step_by(hop) {
                *v /= sum.sqrt();
            }
        }
        // Modulate by half a bin before the FFT. Spectrum k mirrors N-1-k.
        // Use signed time relative to the window centre for phase gradients.
        let window = win
            .into_iter()
            .enumerate()
            .map(|(i, w)| {
                let phase = -PI * (i as f64 / n as f64 - 0.5);
                Z(cos(phase) * w, sin(phase) * w)
            })
            .collect();
        let rotations = (0..n / 2)
            .map(|k| {
                let phase = TAU * (k as f64 + 0.5) * 0.25;
                Z(cos(phase), sin(phase))
            })
            .collect();
        Self {
            fft: Plan::new(n),
            scratch: vec![[0.; 2]; n],
            window,
            rotations,
        }
    }
    fn analyse(&mut self, x: &[Stereo], center: isize, ch: usize, bins: &mut [Z]) {
        let half = bins.len();
        for (i, w) in self.window.iter().enumerate() {
            let idx = (center + i as isize - half as isize) as usize;
            let Z(re, im) = w.scale(x.get(idx).map_or(0., |s| f64::from(s[ch])));
            self.scratch[i ^ half] = [re, im];
        }
        self.fft.transform(&mut self.scratch, false);
        for (v, &[a, b]) in bins.iter_mut().zip(&self.scratch) {
            *v = Z(a, b);
        }
    }
    fn synthesise(&mut self, bins: &[Z], center: usize, ch: usize, ola: &mut [[f64; 2]]) {
        let n = self.scratch.len();
        for (i, &Z(re, im)) in bins.iter().enumerate() {
            self.scratch[i] = [re, im];
            self.scratch[n - 1 - i] = [re, -im];
        }
        self.fft.transform(&mut self.scratch, true);
        for (i, w) in self.window.iter().enumerate() {
            let [re, im] = self.scratch[i ^ (n / 2)];
            ola[(center + i) % n][ch] += re * w.0 + im * w.1;
        }
    }
}

struct Channel {
    input: Vec<Z>,
    last: Vec<Z>,
    output: Vec<Z>,
    power: Vec<f64>,
    predicted: Vec<Z>,
    level: Vec<f64>,
}
impl Channel {
    fn new(bands: usize) -> Self {
        let zeros = || vec![Z::default(); bands];
        Self {
            input: zeros(),
            last: zeros(),
            output: zeros(),
            predicted: zeros(),
            power: vec![0.; bands],
            level: vec![0.; bands],
        }
    }
    fn preliminary(&mut self, map: &[(f64, f64)]) {
        for (b, &(index, gradient)) in map.iter().enumerate() {
            let previous = self.level[b];
            let input = sample(&self.input, index);
            self.predicted[b] = input;
            self.level[b] = energy(&self.power, index) * max(gradient, 0.);
            let delta = input.mul(sample(&self.last, index).conj());
            self.output[b] = self.output[b]
                .mul(delta)
                .scale(1. / (max(previous, self.level[b]) + FLOOR));
        }
    }
    fn set_phase(&mut self, b: usize, mut phase: Z) {
        let mut power = phase.norm();
        if power <= FLOOR {
            phase = self.predicted[b];
            power = phase.norm() + FLOOR;
        }
        self.output[b] = phase.scale((self.level[b] / power).sqrt());
    }
    fn twist(&self, k: usize, map: &[(f64, f64)], step: f64) -> Z {
        self.predicted[k].mul(sample(&self.input, map[k].0 - step).conj())
    }
}

fn predict(channels: &mut [Channel; 2], map: &[(f64, f64)], factor: f64, frame: usize) {
    let factor = max(0.5, factor);
    for ch in channels.iter_mut() {
        ch.preliminary(map);
    }
    for b in 0..map.len() {
        let main = usize::from(channels[1].level[b] > channels[0].level[b]);
        let ch = &mut channels[main];
        // Upwards neighbours have already been refined. Downwards neighbours
        // still carry the preliminary horizontal prediction.
        let mut phase = Z::default();
        let factors = if factor > 2. {
            let r = philox(0x53534d54, 0, frame as u64, b as u64);
            [r[0], r[1]].map(|v| 4. - factor + (2. * factor - 4.) * (v as f64 / 4294967296.))
        } else {
            [factor; 2]
        };
        for d in [1, 4] {
            if b >= d {
                phase = phase.add(ch.output[b - d].mul(ch.twist(b, map, d as f64 * factors[0])));
            }
        }
        for d in [1, 4] {
            if b + d < map.len() {
                phase = phase
                    .add(ch.output[b + d].mul(ch.twist(b + d, map, d as f64 * factors[1]).conj()));
            }
        }
        ch.set_phase(b, phase);
        let (primary, source) = (ch.output[b], ch.predicted[b]);
        let other = &mut channels[1 - main];
        other.set_phase(b, primary.mul(other.predicted[b].mul(source.conj())));
    }
}

// Regions above a two-pass smoothed energy curve supply the peak centroids.
// Smoothstep offsets preserve unit slope at each partial.
fn pitch_map(
    power: &[f64],
    smooth: &mut [f64],
    peaks: &mut Vec<(f64, f64)>,
    map: &mut [(f64, f64)],
    pitch: f64,
) {
    if pitch == 1. {
        for (i, v) in map.iter_mut().enumerate() {
            *v = (i as f64, 1.);
        }
        return;
    }
    smooth.copy_from_slice(power);
    let mut state = 0.;
    for _ in 0..2 {
        for v in smooth.iter_mut().rev() {
            state += (*v - state) * (1. / 3.);
            *v = state;
        }
        for v in smooth.iter_mut() {
            state += (*v - state) * (1. / 3.);
            *v = state;
        }
    }
    peaks.clear();
    let mut k = 0;
    while k < power.len() {
        let (mut sum, mut moment) = (0., 0.);
        while k < power.len() && power[k] > smooth[k] {
            sum += power[k];
            moment += k as f64 * power[k];
            k += 1;
        }
        if sum > 0. {
            let src = moment / sum;
            peaks.push((src, (src + 0.5) * pitch - 0.5));
        }
        k += 1;
    }
    let mut next = 0;
    for (i, v) in map.iter_mut().enumerate() {
        let b = i as f64;
        while next < peaks.len() && peaks[next].1 <= b {
            next += 1;
        }
        *v = if peaks.is_empty() {
            (b, 1.)
        } else if next == 0 || i >= peaks.last().unwrap().1 as usize {
            let (src, dst) = if next == 0 {
                peaks[0]
            } else {
                peaks[peaks.len() - 1]
            };
            (b + (src - dst), 1.)
        } else {
            let (a, x) = peaks[next - 1];
            let (c, y) = peaks[next];
            let scale = 1. / (y - x);
            let t = (b - x) * scale;
            let offset = c - y - a + x;
            (
                b + (a - x) + t * t * (3. - 2. * t) * offset,
                1. + 6. * t * (1. - t) * (offset * scale),
            )
        };
    }
}

#[derive(Default)]
struct Fundamental {
    weighted: f64,
    weight: f64,
}
impl Fundamental {
    fn estimate(&mut self, p: &[f64]) -> f64 {
        let mut top = [0usize; 3];
        for b in 1..p.len() - 1 {
            if p[b] < p[b - 1] || p[b] <= p[b + 1] || p[b] <= p[top[0]] {
                continue;
            }
            top[0] = b;
            if p[top[0]] > p[top[1]] {
                top.swap(0, 1);
            }
            if p[top[1]] > p[top[2]] {
                top.swap(1, 2);
            }
        }
        let mut period = top[2];
        let weight = p[period];
        for (i, threshold) in [(top[1], 0.1), (top[0], 0.01)] {
            if p[i] <= weight * threshold {
                break;
            }
            let d = i.abs_diff(period);
            if d > period / 8 && d < period * 7 / 8 {
                period %= d;
            }
        }
        self.weighted += (period as f64 * weight - self.weighted) * 0.25;
        self.weight += (weight - self.weight) * 0.25;
        self.weighted / (self.weight + 1e-30)
    }
    fn apply(&mut self, metric: &mut [f64], channels: &mut [Channel; 2], pitch: f64, formant: f64) {
        let f = self.estimate(metric);
        let decay = 1. - 1. / (f * 0.5 + 1.);
        if decay == 0. {
            return;
        }
        let mut state = 0.;
        for closing in [false, true] {
            for _ in 0..2 {
                let mut step = |e: &mut f64| {
                    state = if closing {
                        min(*e, state / decay)
                    } else {
                        max(*e, state * decay)
                    };
                    *e = state;
                };
                metric.iter_mut().rev().for_each(&mut step);
                metric.iter_mut().for_each(step);
            }
        }
        for (b, &v) in metric.iter().enumerate() {
            let band = (b as f64 + 0.5) * pitch;
            let target = if band / formant > metric.len() as f64 * 2. {
                band + (1. - formant) * metric.len() as f64 * 2.
            } else {
                band / formant
            };
            let scale = if target < 0.5 {
                0.
            } else {
                energy(metric, target - 0.5) / (v + 1e-30)
            };
            for ch in channels.iter_mut() {
                ch.power[b] *= scale;
            }
        }
    }
}

fn position(w: &Warp, frame: usize) -> usize {
    let i = w
        .markers
        .partition_point(|m| m[1] <= frame)
        .min(w.markers.len() - 1);
    let [a, x] = w.markers[i - 1];
    let [b, y] = w.markers[i];
    a + ((((frame - x) as u64 * (b - a) as u64) + ((y - x) as u64 / 2)) / (y - x) as u64) as usize
}

pub(super) fn render(x: &[Stereo], y: &mut [Stereo], rate: u32, w: &Warp) {
    // Approximate the 120 ms preset with the nearest radix-2 length.
    let n = ((rate as usize * 8 / 100).next_power_of_two()).min(16384);
    let hop = n / 4;
    let bands = n / 2;
    let mut transform = Transform::new(n);
    let mut ola = vec![[0.; 2]; n];
    let mut channels = [Channel::new(bands), Channel::new(bands)];
    let mut power = vec![0.; bands];
    let mut smooth = power.clone();
    let mut peaks = Vec::with_capacity(bands / 2);
    let mut map = vec![(0., 1.); bands];
    let mut fundamental = Fundamental::default();
    let pitch = exp2(w.pitch_cents as f64 / 1200.);
    let formant = exp2(w.formant_cents as f64 / 1200.);
    let mut last = 0;
    for center in (0..y.len() + bands).step_by(hop) {
        let src = position(w, center);
        let delta = src - last;
        let factor = if center == 0 {
            min(hop as f64, w.markers[1][1] as f64 / w.markers[1][0] as f64)
        } else {
            hop as f64 / delta.max(1) as f64
        };
        power.fill(0.);
        for (c, ch) in channels.iter_mut().enumerate() {
            if center == 0 || delta > 0 {
                if center == 0 || delta.abs_diff(hop) > 1 {
                    transform.analyse(x, src as isize - hop as isize, c, &mut ch.last);
                } else {
                    ch.last.copy_from_slice(&ch.input);
                }
                transform.analyse(x, src as isize, c, &mut ch.input);
                for (b, &rot) in transform.rotations.iter().enumerate() {
                    ch.last[b] = ch.last[b].mul(rot);
                    ch.output[b] = ch.output[b].mul(rot);
                }
            } else {
                ch.last.copy_from_slice(&ch.input);
            }
            for (b, p) in power.iter_mut().enumerate() {
                ch.power[b] = ch.input[b].norm();
                *p += ch.power[b];
            }
        }
        pitch_map(&power, &mut smooth, &mut peaks, &mut map, pitch);
        if formant != 1. || (pitch != 1. && w.preserve_formants) {
            fundamental.apply(
                &mut power,
                &mut channels,
                if w.preserve_formants { pitch } else { 1. },
                formant,
            );
        }
        predict(&mut channels, &map, factor, center);
        for (c, ch) in channels.iter().enumerate() {
            transform.synthesise(&ch.output, center, c, &mut ola);
        }
        for i in 0..hop {
            let value = std::mem::take(&mut ola[(center + i) % n]);
            if let Some(j) = (center + i).checked_sub(bands)
                && let Some(out) = y.get_mut(j)
            {
                // Signalsmith reset starts missing pre-roll at 0.1 weight.
                let weight = if j < hop {
                    1. - 0.9 * transform.window[3 * hop + j].norm()
                } else {
                    1.
                };
                *out = value.map(|v| (v / weight) as f32);
            }
        }
        last = src;
    }
}
