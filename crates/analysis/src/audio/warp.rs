//! Offline clip preparation. Source and destination markers are sample boundaries.
use super::{Error, PI, Result, Stereo, cos, fft, max, sin, valid_rate};
use alujo_dsp::math::wide::floor;
mod signalsmith;
use alujo_model::model::Warp;
use std::f64::consts::TAU;

pub fn stretch(input: &[Stereo], rate: u32, w: &Warp) -> Result<Vec<Stereo>> {
    if !valid_rate(rate)
        || !w.ticks.is_empty()
        || !(-2400..=2400).contains(&w.pitch_cents)
        || !(-1200..=1200).contains(&w.formant_cents)
        || !matches!(w.mode.as_str(), "beats" | "tones" | "full" | "resample")
        || !(2..=4096).contains(&w.markers.len())
        || w.markers[0] != [0, 0]
        || w.markers
            .windows(2)
            .any(|m| m[0][0] >= m[1][0] || m[0][1] >= m[1][1])
        || w.markers
            .last()
            .is_none_or(|m| m[0] != input.len() || m[1] > 67_108_864)
    {
        return Err(Error::new(
            "E_RANGE",
            "warp",
            "Invalid mode, markers or duration",
        ));
    }
    let _fp = alujo_dsp::environment::AudioFp::enter();
    let mut out = vec![[0.; 2]; w.markers.last().unwrap()[1]];
    if w.mode == "full" {
        if w.markers.iter().all(|m| m[0] == m[1]) && w.pitch_cents == 0 && w.formant_cents == 0 {
            out.copy_from_slice(input);
        } else {
            signalsmith::render(input, &mut out, rate, w);
            if w.transients && w.pitch_cents == 0 && w.formant_cents == 0 {
                // Preserve the original attack, with short tapered shoulders.
                let edge = (rate / 500) as usize;
                for src in onsets(input, rate) {
                    let dst = w.destination(src);
                    for i in 0..edge * 5 {
                        let Some(a) = (src + i).checked_sub(edge).and_then(|j| input.get(j)) else {
                            continue;
                        };
                        let Some(b) = (dst + i).checked_sub(edge).and_then(|j| out.get_mut(j))
                        else {
                            continue;
                        };
                        let r = i.min(5 * edge - i).min(edge) as f64 / edge as f64;
                        let mix = (0.5 - 0.5 * cos(PI * r)) as f32;
                        for c in 0..2 {
                            b[c] += (a[c] - b[c]) * mix;
                        }
                    }
                }
            }
        }
    } else {
        for pair in w.markers.windows(2) {
            let x = &input[pair[0][0]..pair[1][0]];
            let y = &mut out[pair[0][1]..pair[1][1]];
            if x.len() == y.len() {
                y.copy_from_slice(x);
                continue;
            }
            match w.mode.as_str() {
                "beats" => beats(x, y, rate, w.transients),
                "tones" if x.len() >= 128 => tones(x, y, rate),

                _ => respeed(x, y),
            }
        }
    }
    if out.iter().flatten().any(|v| !v.is_finite()) {
        return Err(Error::new("E_RANGE", "warp", "Non-finite output"));
    }
    Ok(out)
}
fn respeed(x: &[Stereo], y: &mut [Stereo]) {
    let scale = x.len() as f64 / y.len() as f64;
    for (j, out) in y.iter_mut().enumerate() {
        let t = j as f64 * scale;
        let a = t as usize;
        let b = (a + 1).min(x.len() - 1);
        for c in 0..2 {
            out[c] = x[a][c] + (x[b][c] - x[a][c]) * (t - a as f64) as f32;
        }
    }
}
fn beats(x: &[Stereo], y: &mut [Stereo], rate: u32, loop_tails: bool) {
    let mut cuts = onsets(x, rate);
    cuts.retain(|&i| i > 0 && i < x.len());
    cuts.insert(0, 0);
    cuts.push(x.len());
    for pair in cuts.windows(2) {
        let a = pair[0] * y.len() / x.len();
        let b = pair[1] * y.len() / x.len();
        let n = (pair[1] - pair[0]).min(b - a);
        y[a..a + n].copy_from_slice(&x[pair[0]..pair[0] + n]);
        let n = if loop_tails && n >= 32 && n < b - a {
            // Repeat the tail without retriggering the attack. Overlap the seam.
            let span = (n / 2).min(rate as usize / 25);
            let fade = (span / 4).min(rate as usize / 250);
            let mut head = a + n - fade;
            while head < b {
                for j in 0..span.min(b - head) {
                    let g = if j >= fade {
                        1.
                    } else {
                        (0.5 - 0.5 * cos(PI * j as f64 / fade as f64)) as f32
                    };
                    for c in 0..2 {
                        y[head + j][c] += (x[pair[0] + n - span + j][c] - y[head + j][c]) * g;
                    }
                }
                head += span - fade;
            }
            b - a
        } else {
            n
        };
        let ramp = n.min(rate as usize / 500);
        for i in 0..ramp {
            for v in &mut y[a + n - 1 - i] {
                *v *= i as f32 / ramp as f32;
            }
        }
    }
}
// Estimate the dominant period by normalized correlation, then overlap
// pitch-synchronous Hann grains at the nearest input period.
fn tones(x: &[Stereo], y: &mut [Stereo], rate: u32) {
    let mut center = 0;
    let mut period = (rate as usize / 200).min(x.len() / 4);
    let mut next = 0;
    let mut anchor = 0;
    while center < y.len() + period {
        let pos = center * x.len() / y.len();
        if center >= next {
            let lo = (rate as usize / 900).max(4);
            let hi = (rate as usize / 55).min(x.len() / 3);
            let start = pos.min(x.len() - 2 * hi);
            let mut best = -1.;
            for lag in lo..=hi {
                let (mut xy, mut xx, mut yy) = (0., 1e-20, 1e-20);
                for i in (start..start + hi).step_by(4) {
                    let a = f64::from(x[i][0]);
                    let b = f64::from(x[i + lag][0]);
                    xy += a * b;
                    xx += a * a;
                    yy += b * b;
                }
                let score = xy / (xx * yy).sqrt() - 0.01 * lag as f64 / hi as f64;
                if score > best {
                    best = score;
                    period = lag;
                }
            }
            next = center + rate as usize / 20;
            anchor = pos;
        }
        let src = anchor + ((pos - anchor + period / 2) / period) * period;
        for j in 0..2 * period {
            if center + j < period || src + j < period {
                continue;
            }
            let at = center + j - period;
            let source = src + j - period;
            if at >= y.len() || source >= x.len() {
                break;
            }
            let g = (0.5 - 0.5 * cos(PI * j as f64 / period as f64)) as f32;
            for c in 0..2 {
                y[at][c] += g * x[source][c];
            }
        }
        center += period;
    }
    y[0] = x[0];
}
/// Positive spectral flux with local adaptive threshold and sample backtracking.
pub fn onsets(x: &[Stereo], rate: u32) -> Vec<usize> {
    if x.is_empty() || !valid_rate(rate) {
        return vec![];
    }
    const N: usize = 512;
    const H: usize = 128;
    let mut prev = [0.; N / 2];
    let mut block = [[0.; 2]; N];
    let mut flux = vec![0.];
    for pos in (0..x.len()).step_by(H) {
        for (i, s) in block.iter_mut().enumerate() {
            let v = (pos + i)
                .checked_sub(N / 2)
                .and_then(|j| x.get(j))
                .copied()
                .unwrap_or_default();
            // Pack the two channels into one complex FFT. Summing signed PCM
            // first would miss attacks with opposite polarity on L and R.
            let win = 0.5 - 0.5 * cos(TAU * i as f64 / N as f64);
            *s = [f64::from(v[0]) * win, f64::from(v[1]) * win];
        }
        fft(&mut block, false).expect("fixed FFT length");
        let mut sum = 0.;
        for (i, p) in prev.iter_mut().enumerate() {
            let [a, b] = block[i];
            let [c, d] = block[(N - i) % N];
            let amp = (a * a + b * b + c * c + d * d).sqrt();
            sum += max(0., amp - *p);
            *p = amp;
        }
        flux.push(sum);
    }
    let mut hits = vec![];
    for i in 1..flux.len() {
        let window = &flux[i.saturating_sub(12)..(i + 13).min(flux.len())];
        if flux[i] < 1e-6
            || flux[i] < flux[i - 1]
            || flux.get(i + 1).is_some_and(|v| *v >= flux[i])
            || flux[i] < window.iter().sum::<f64>() * 1.7 / window.len() as f64
        {
            continue;
        }
        let pos = (i - 1) * H;
        let lo = pos.saturating_sub(N / 2);
        let hi = (pos + N / 2).min(x.len());
        let amp = |v: &Stereo| {
            max(
                max(v[0] as f64, -v[0] as f64),
                max(v[1] as f64, -v[1] as f64),
            ) as f32
        };
        let peak = x[lo..hi]
            .iter()
            .map(amp)
            .fold(0f32, |a, b| if a > b { a } else { b });
        let start = lo
            + x[lo..hi]
                .iter()
                .position(|v| amp(v) >= peak * 0.18)
                .unwrap_or(0);
        if hits.last().is_none_or(|&n| start >= n + rate as usize / 40) {
            hits.push(start);
        }
    }
    hits
}

/// Rank tempo and first beat by timing error on a beat grid.
pub fn tempo_guesses(events: &[usize], rate: u32) -> Vec<(u32, usize)> {
    if events.len() < 2 || !valid_rate(rate) {
        return vec![];
    }
    let mut scores: Vec<_> = (50..=200)
        .map(|bpm| {
            let beat = rate as f64 * 60. / bpm as f64;
            let (error, anchor) = events
                .iter()
                .take(8)
                .map(|&a| {
                    let score = events
                        .iter()
                        .take(1024)
                        .map(|&t| {
                            let beats = t.abs_diff(a) as f64 / beat;
                            let d = beats - floor(beats + 0.5);
                            d * d
                        })
                        .sum::<f64>();
                    (score, a)
                })
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .unwrap();
            (error, bpm, anchor)
        })
        .collect();
    scores.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut top = Vec::<(u32, usize)>::new();
    for (_, b, t) in scores {
        if top.iter().all(|(n, _)| n.abs_diff(b) > 3) {
            top.push((b, t));
        }
        if top.len() == 3 {
            break;
        }
    }
    top
}

pub fn regions(x: &[Stereo], threshold: f32, minimum: usize, pad: usize) -> Vec<[usize; 2]> {
    let mut runs: Vec<[usize; 2]> = vec![];
    let mut start = None;
    for i in 0..=x.len() {
        if i < x.len() && x[i].iter().any(|v| *v >= threshold || *v <= -threshold) {
            start.get_or_insert(i);
        } else if let Some(a) = start.take() {
            let lo = a.saturating_sub(pad);
            let hi = i.saturating_add(pad).min(x.len());
            if let Some([_, last]) = runs.last_mut()
                && lo <= *last
            {
                *last = hi;
            } else {
                runs.push([lo, hi]);
            }
        }
    }
    runs.retain(|[a, b]| b - a >= minimum);
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tempo_and_onsets_match_ten_numbered_phrases() {
        for bpm in [65, 78, 91, 99, 108, 120, 134, 145, 169, 188] {
            let intervals: Vec<usize> = (0..8).map(|i| 524 + 480000 * i / bpm).collect();
            let mut x = vec![[0.; 2]; intervals[7] + 600];
            for &at in &intervals {
                x[at] = [0.7; 2];
            }
            let hits = onsets(&x, 8000);
            assert_eq!(hits, intervals);
            assert!(
                tempo_guesses(&hits, 8000)
                    .iter()
                    .any(|g| g.0 as usize == bpm)
            );
        }
    }
    #[test]
    fn opposite_channels_and_marker_positions() {
        let mut x = vec![[0.; 2]; 48000];
        let positions = [4096, 9500, 21333, 39120];
        for i in positions {
            x[i] = [0.5, -0.5];
        }
        assert_eq!(onsets(&x, 48000), positions);
        for mode in ["beats", "resample", "tones", "full"] {
            let markers = vec![
                [0, 0],
                [4096, 5120],
                [9500, 10001],
                [21333, 24000],
                [39120, 38100],
                [48000, 48000],
            ];
            let y = stretch(
                &x,
                48000,
                &Warp {
                    mode: mode.into(),
                    markers: markers.clone(),
                    ..Default::default()
                },
            )
            .unwrap();
            for &[_, target] in &markers[1..5] {
                let peak = (target - 120..target + 120)
                    .max_by(|&i, &j| (y[i][0] * y[i][0]).total_cmp(&(y[j][0] * y[j][0])))
                    .unwrap();
                assert!(
                    peak.abs_diff(target) <= 48 && y[peak][0] * y[peak][0] > 0.01,
                    "{mode} at {target}: peak {peak}"
                );
            }
        }
    }
    #[test]
    fn warp_modes_preserve_identity_and_obey_marker_duration() {
        let x: Vec<_> = (0..8000)
            .map(|i| [(sin(TAU * 200. * i as f64 / 8000.) * 0.25) as f32; 2])
            .collect();
        for mode in ["resample", "beats", "tones", "full"] {
            let mut w = Warp {
                mode: mode.into(),
                markers: vec![[0, 0], [8000, 8000]],
                ..Default::default()
            };
            assert_eq!(stretch(&x, 8000, &w).unwrap(), x);
            w.markers = vec![[0, 0], [4000, 4800], [8000, 8400]];
            let y = stretch(&x, 8000, &w).unwrap();
            assert_eq!(y.len(), 8400);
            assert_eq!(y, stretch(&x, 8000, &w).unwrap());
            let crossings = y[500..4300]
                .windows(2)
                .filter(|w| w[0][0] < 0. && w[1][0] >= 0.)
                .count();
            if mode == "tones" || mode == "full" {
                assert!((92..=98).contains(&crossings), "{mode} {crossings}");
            }
            w.markers[1][1] = 0;
            assert!(stretch(&x, 8000, &w).is_err());
        }
        assert_eq!(
            regions(&[[0.; 2], [0.4; 2], [0.3; 2], [0.; 2], [0.; 2]], 0.2, 2, 1),
            [[0, 4]]
        );
    }

    #[test]
    fn signalsmith_pitch_formants_and_tail_modes() {
        let x = (0..8000)
            .map(|i| [(0.2 * sin(TAU * i as f64 / 40.)) as f32; 2])
            .collect::<Vec<_>>();
        let mut w = Warp {
            mode: "full".into(),
            markers: vec![[0, 0], [8000, 8000]],
            pitch_cents: 1200,
            ..Default::default()
        };
        let shifted = stretch(&x, 8000, &w).unwrap();
        let crossings = shifted[1000..7000]
            .windows(2)
            .filter(|p| p[0][0] < 0. && p[1][0] >= 0.)
            .count();
        assert!((296..=304).contains(&crossings), "{crossings}");
        w.preserve_formants = true;
        w.formant_cents = -300;
        w.markers[1][1] = 25000;
        let y = stretch(&x, 8000, &w).unwrap();
        assert_eq!(y.len(), 25000);
        assert_eq!(stretch(&x, 8000, &w).unwrap(), y);
        w.formant_cents = 1201;
        assert!(stretch(&x, 8000, &w).is_err());
        w = Warp {
            mode: "beats".into(),
            markers: vec![[0, 0], [128, 512]],
            ..Default::default()
        };
        let tail = [[0.25; 2]; 128];
        assert_eq!(stretch(&tail, 8000, &w).unwrap()[320], [0.; 2]);
        w.transients = true;
        assert_eq!(stretch(&tail, 8000, &w).unwrap()[320], [0.25; 2]);
    }
}
