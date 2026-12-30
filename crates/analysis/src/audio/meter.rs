//! Stereo K weighting and gated BS.1770 measurements, 100 ms hops.
use super::{Error, PI, Result, Stereo, amplitude, db, magnitude, max, valid_rate};
use alujo_dsp::math::wide::{cos, exp, min, pow, sin, tan};
use serde_json::{Value, json};
use std::collections::VecDeque;

struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    state: [[f64; 2]; 2],
}
impl Biquad {
    fn new(rate: u32, shelf: bool) -> Self {
        // Bilinear transform of the two K-weighting sections. The RLB
        // high-pass keeps an unscaled [1,-2,1] numerator by design.
        let (freq, q) = if shelf {
            (1681.974450955533, 0.7071752369554196)
        } else {
            (38.13547087602444, 0.5003270373238773)
        };
        let k = tan(PI * freq / rate as f64);
        let a0 = 1. + k / q + k * k;
        let a = [2. * (k * k - 1.) / a0, (1. - k / q + k * k) / a0];
        let b = if shelf {
            let vh = amplitude(3.999843853973347);
            let vb = pow(vh, 0.4996667741545416);
            [
                (vh + vb * k / q + k * k) / a0,
                2. * (k * k - vh) / a0,
                (vh - vb * k / q + k * k) / a0,
            ]
        } else {
            [1., -2., 1.]
        };
        Self {
            a,
            b,
            state: [[0.; 2]; 2],
        }
    }
    fn step(&mut self, c: usize, x: f64) -> f64 {
        let s = &mut self.state[c];
        let y = self.b[0] * x + s[0];
        s[0] = self.b[1] * x - self.a[0] * y + s[1];
        s[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// The original samples form phase zero. Three fractional-delay filters
/// evaluate the remaining phases at +1/4, +1/2 and +3/4 of one sample.
const TAPS: usize = 24;
fn phases() -> [[f64; 3]; TAPS] {
    let mut taps: [[f64; 3]; TAPS] = std::array::from_fn(|k| {
        std::array::from_fn(|p| {
            let x = PI * (k as f64 - (TAPS / 2 - 1) as f64 - (p + 1) as f64 * 0.25);
            let t = x * 2. / TAPS as f64;
            (sin(x) / x) * (0.42 + 0.5 * cos(t) + 0.08 * cos(2. * t))
        })
    });
    for p in 0..3 {
        let sum = taps.iter().map(|v| v[p]).sum::<f64>();
        for row in &mut taps {
            row[p] /= sum;
        }
    }
    taps
}

fn oversampled_peak(pcm: &[Stereo], sample_peak: f64) -> f64 {
    if sample_peak == 0. {
        return 0.;
    }
    let taps = phases();
    let mut high = sample_peak;
    // Include both filter transients, using zero extension, even for a
    // one-frame signal. The hot path has no per-tap boundary checks.
    let mut boundary = [[0.; 2]; TAPS];
    for i in 0..pcm.len() + TAPS - 1 {
        let window = if i + 1 < TAPS || i >= pcm.len() {
            boundary.fill([0.; 2]);
            let start = (i + 1).saturating_sub(TAPS);
            let end = (i + 1).min(pcm.len());
            let offset = TAPS.saturating_sub(i + 1);
            boundary[offset..offset + (end - start)].copy_from_slice(&pcm[start..end]);
            &boundary[..]
        } else {
            &pcm[i + 1 - TAPS..=i]
        };
        let mut peak = [[0.; 2]; 3];
        for (&[l, r], weight) in window.iter().zip(&taps) {
            for p in 0..3 {
                peak[p][0] += l as f64 * weight[p];
                peak[p][1] += r as f64 * weight[p];
            }
        }
        for v in peak.into_iter().flatten() {
            high = max(high, magnitude(v));
        }
    }
    high
}

fn loudness(power: f64) -> f64 {
    max(db(power) - 0.691, -160.)
}
fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len().max(1) as f64
}

fn gated(blocks: &[f64], relative: f64) -> Vec<f64> {
    let mut accepted: Vec<_> = blocks
        .iter()
        .copied()
        .filter(|&e| loudness(e) > -70.)
        .collect();
    let threshold = mean(&accepted) * relative;
    accepted.retain(|&e| e > threshold);
    accepted
}
fn lra(short: &[f64]) -> f64 {
    let mut values = gated(short, 0.01);
    if values.len() < 2 {
        return 0.;
    }
    values.sort_by(f64::total_cmp);
    let percentile = |p: usize| loudness(values[((values.len() - 1) * p + 50) / 100]);
    percentile(95) - percentile(10)
}

struct Report {
    integrated: f64,
    momentary: f64,
    short: f64,
    range: f64,
    peak: f64,
    true_peak: f64,
    clipped: usize,
    count: usize,
}

impl Report {
    fn scan(rate: u32, pcm: &[Stereo]) -> Self {
        let mut shelf = Biquad::new(rate, true);
        let mut high_pass = Biquad::new(rate, false);
        let mut energy = Vec::new();
        let mut clipped = 0;
        let mut peak = 0.;
        let mut start = 0;
        for hop in 1.. {
            let end = (hop * rate as usize + 5) / 10;
            let mut sum = 0.;
            for frame in &pcm[start..end.min(pcm.len())] {
                clipped += usize::from(frame.iter().any(|&v| magnitude(v as f64) >= 1.));
                for (c, &sample) in frame.iter().enumerate() {
                    peak = max(peak, magnitude(sample as f64));
                    let y = high_pass.step(c, shelf.step(c, sample as f64));
                    sum += y * y;
                }
            }
            if end > pcm.len() {
                break;
            }
            energy.push(sum / (end - start) as f64);
            start = end;
        }
        let momentary: Vec<f64> = energy.windows(4).map(mean).collect();
        let short: Vec<f64> = energy.windows(30).map(mean).collect();
        let blocks = gated(&momentary, 0.1);
        let maximum = |powers: &[f64]| loudness(powers.iter().copied().fold(0., max));
        Self {
            integrated: loudness(mean(&blocks)),
            momentary: maximum(&momentary),
            short: maximum(&short),
            range: lra(&short),
            peak: db(peak * peak),
            true_peak: {
                let tp = oversampled_peak(pcm, peak);
                db(tp * tp)
            },
            clipped,
            count: blocks.len(),
        }
    }
    fn json(&self) -> Value {
        json!({"lufs_i":self.integrated,"lufs_m_max":self.momentary,
            "lufs_s_max":self.short,"lra_lu":self.range,"peak_dbfs":self.peak,
            "true_peak_dbtp":self.true_peak,"clipped_frames":self.clipped,
            "gated_blocks":self.count})
    }
}

pub fn measure(rate: u32, pcm: &[Stereo]) -> Value {
    if !valid_rate(rate) {
        return json!({"error":"unsupported sample rate"});
    }
    let _guard = alujo_dsp::environment::AudioFp::enter();
    Report::scan(rate, pcm).json()
}

fn apply_gain(pcm: &mut [Stereo], gain: f64) {
    for sample in pcm.iter_mut().flatten() {
        *sample = (*sample as f64 * gain) as f32;
    }
}

// Stereo-linked peak control. Process only when an ordinary gain change
// would exceed the requested ceiling. Bound attenuation using 5 ms of
// future samples; verify inter-sample peaks separately after processing.
fn limit(rate: u32, pcm: &mut [Stereo], gain: f64, ceiling: f64) {
    let look = (rate / 200) as usize;
    let mut queue: VecDeque<(usize, f64)> = VecDeque::with_capacity(look + 1);
    let release = 1. - exp(-1. / (0.08 * rate as f64));
    let mut applied = gain;
    for i in 0..pcm.len() + look {
        if let Some(&[l, r]) = pcm.get(i) {
            let peak = max(magnitude(l as f64), magnitude(r as f64));
            while queue.back().is_some_and(|&(_, p)| p <= peak) {
                queue.pop_back();
            }
            queue.push_back((i, peak));
        }
        if i < look {
            continue;
        }
        let current = i - look;
        let &(id, peak) = queue.front().unwrap();
        applied = min(
            applied + (gain - applied) * release,
            ceiling / max(peak, 1e-15),
        );
        for v in &mut pcm[current] {
            *v = (*v as f64 * applied) as f32;
        }
        if id == current {
            queue.pop_front();
        }
    }
}

pub fn normalize(rate: u32, pcm: &mut [Stereo], lufs: f64, tp: f64) -> Result<Value> {
    if !valid_rate(rate) || !(-70.0..=0.).contains(&lufs) || !(-70.0..=0.).contains(&tp) {
        return Err(Error::new(
            "E_RANGE",
            "normalize",
            "Expected a valid rate and LUFS/dBTP targets between -70 and 0",
        ));
    }
    if !pcm.iter().flatten().all(|v| v.is_finite()) {
        return Err(Error::new("E_RANGE", "normalize", "Non-finite audio"));
    }
    let _guard = alujo_dsp::environment::AudioFp::enter();
    let mut report = Report::scan(rate, pcm);
    let mut rounds = 0;
    let mut limit_margin = 0.;
    // The maximum aggregate gain is the linear headroom plus at most
    // 6 dB of peak reduction across all iterations.
    let mut remaining_boost = tp - report.true_peak + 6.;
    while rounds < 4 {
        let delta = if report.count == 0 {
            0.
        } else {
            lufs - report.integrated
        };
        if magnitude(delta) < 0.05 && report.true_peak <= tp {
            break;
        }
        if rounds == 3 && report.true_peak > tp {
            apply_gain(pcm, amplitude(tp - report.true_peak - 0.001));
        } else if report.true_peak + delta > tp {
            // Never chase loudness by repeatedly flattening a quiet
            // transient. Leave an explicit miss if >6 dB would be shaved.
            let requested = min(delta, remaining_boost);
            if requested <= 0. && report.true_peak <= tp {
                break;
            }
            remaining_boost -= requested;
            let overshoot = report.true_peak - report.peak;
            limit_margin = max(limit_margin, overshoot + 0.01);
            if rounds == 3 {
                apply_gain(
                    pcm,
                    amplitude(min(requested, tp - report.true_peak - 0.001)),
                );
            } else {
                limit(
                    rate,
                    pcm,
                    amplitude(requested),
                    amplitude(tp - limit_margin),
                );
            }
        } else {
            let requested = min(delta, remaining_boost);
            if requested <= 0. && delta > 0. {
                break;
            }
            apply_gain(pcm, amplitude(requested));
            remaining_boost -= requested;
        }
        rounds += 1;
        report = Report::scan(rate, pcm);
    }
    let mut result = report.json();
    result["target_met"] = json!(
        report.count > 0 && magnitude(report.integrated - lufs) <= 0.2 && report.true_peak <= tp
    );
    result["rounds"] = json!(rounds);
    result["target_lufs"] = json!(lufs);
    result["ceiling_dbtp"] = json!(tp);
    Ok(result)
}
