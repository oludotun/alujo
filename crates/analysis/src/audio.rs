//! Deterministic stereo sample conversion, metering and spectral analysis.
//! Import decoders are native. The render engine only consumes decoded PCM.
use crate::{Error, Result};
use alujo_dsp::Stereo;
use alujo_dsp::math::wide::{cos, exp, ln, max, pow, sin};
use std::f64::consts::PI;

mod codec;
mod meter;
mod spectrum;
pub mod warp;

pub use codec::{ClipReader, decode_wav, exercise_loaders, quantize, read, take_header, write};
pub use meter::{measure, normalize};
pub use spectrum::{analyze, fft};

fn magnitude(x: f64) -> f64 {
    max(x, -x)
}
fn amplitude(db: f64) -> f64 {
    exp(db * std::f64::consts::LN_10 / 20.)
}
fn db(power: f64) -> f64 {
    10. * ln(max(power, 1e-16)) / std::f64::consts::LN_10
}

/// Offline, zero-phase, Blackman-windowed polyphase sinc. The phase comes
/// from the absolute output index to avoid cumulative timing drift. Preserve
/// DC near the ends by renormalising the in-bounds taps.
pub fn resample(pcm: &[Stereo], from: u32, to: u32) -> Vec<Stereo> {
    if from == to {
        return pcm.to_owned();
    }
    if pcm.is_empty() || !valid_rate(from) || !valid_rate(to) {
        return vec![];
    }
    let _fp = alujo_dsp::environment::AudioFp::enter();
    let n = ((pcm.len() as u64 * to as u64 + from as u64 / 2) / from as u64) as usize;
    if n > 64 * 1024 * 1024 {
        return vec![];
    }
    let cutoff = to.min(from) as f64 / from as f64;
    let radius = (48. / cutoff) as usize;
    // Most musical rate conversions have a small integer phase count
    // (147 or 160 for 44.1 <-> 48 kHz). Bound memory for arbitrary rates.
    let (mut a, mut b) = (from, to);
    while b > 0 {
        (a, b) = (b, a % b);
    }
    let exact = to / a;
    let phases = exact.min(2048) as usize;
    let mut table = Vec::with_capacity(phases + 1);
    for i in 0..=phases {
        let offset = i as f64 / phases as f64;
        let row: Vec<f64> = (0..2 * radius)
            .map(|k| {
                let x = k as f64 + 1. - radius as f64 - offset;
                let t = PI * x / radius as f64;
                let win = 0.42 + 0.5 * cos(t) + 0.08 * cos(2. * t);
                let z = PI * x * cutoff * 0.95;
                win * if z == 0. { 1. } else { sin(z) / z }
            })
            .collect();
        table.push(row);
    }
    (0..n)
        .map(|i| {
            let num = i as u64 * from as u64;
            let base = (num / to as u64) as usize;
            let phase = (num % to as u64) * phases as u64;
            let idx = (phase / to as u64) as usize;
            let frac = (phase % to as u64) as f64 / to as f64;
            let start = (base + 1).saturating_sub(radius);
            let stop = (base + 1 + radius).min(pcm.len());
            let skip = radius.saturating_sub(base + 1);
            let mut sum = [0.; 2];
            let mut weight = 0.;
            for (k, frame) in pcm[start..stop].iter().enumerate() {
                let l = table[idx][k + skip];
                let r = table[idx + 1][k + skip];
                let w = l + (r - l) * frac;
                weight += w;
                sum[0] += w * frame[0] as f64;
                sum[1] += w * frame[1] as f64;
            }
            sum.map(|x| (x / weight) as f32)
        })
        .collect()
}

fn valid_rate(rate: u32) -> bool {
    (8000..=384000).contains(&rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_preserves_dc_and_reference_time() {
        let dc = resample(&vec![[0.25, -0.5]; 441], 44100, 48000);
        assert_eq!(dc, vec![[0.25, -0.5]; 480]);
        let tone: Vec<_> = (0..4800)
            .map(|i| [sin(2. * PI * 18000. * i as f64 / 48000.) as f32; 2])
            .collect();
        let low = resample(&tone, 48000, 24000);
        assert!(
            low[100..2300]
                .iter()
                .all(|x| magnitude(x[0] as f64) < 0.0001)
        );
        let mut impulse = vec![[0.; 2]; 441];
        impulse[147] = [1.; 2];
        assert_eq!(
            resample(&impulse, 44100, 48000)
                .iter()
                .enumerate()
                .max_by(|a, b| a.1[0].total_cmp(&b.1[0]))
                .unwrap()
                .0,
            160
        );
    }
}

#[cfg(test)]
mod checks;
