//! FFT of packed left/right stereo, third-octave energy and pairwise masking.
use super::{Error, PI, Result, Stereo, cos, db, max, pow, sin, valid_rate};
use alujo_dsp::math::wide::{log2, min};
use serde_json::{Value, json};
use std::collections::BTreeMap;

type Complex = [f64; 2];

pub(super) struct Plan {
    twiddles: Vec<Complex>,
    swaps: Vec<(usize, usize)>,
}
impl Plan {
    pub(super) fn new(n: usize) -> Self {
        let twiddles = (0..n / 2)
            .map(|k| {
                let phase = -2. * PI * k as f64 / n as f64;
                [cos(phase), sin(phase)]
            })
            .collect();
        let swaps = (0..n)
            .filter_map(|i| {
                let j = i.reverse_bits() >> (usize::BITS - n.ilog2());
                (i < j).then_some((i, j))
            })
            .collect();
        Self { twiddles, swaps }
    }
    pub(super) fn transform(&self, input: &mut [Complex], inverse: bool) {
        for &(i, j) in &self.swaps {
            input.swap(i, j);
        }
        let n = input.len();
        let mut width = 2;
        while width <= n {
            let step = n / width;
            for chunk in input.chunks_exact_mut(width) {
                let (a, b) = chunk.split_at_mut(width / 2);
                for (i, (x, y)) in a.iter_mut().zip(b).enumerate() {
                    let [wr, wi] = self.twiddles[i * step];
                    let wi = if inverse { -wi } else { wi };
                    let r = y[0] * wr - y[1] * wi;
                    let im = y[0] * wi + y[1] * wr;
                    *y = [x[0] - r, x[1] - im];
                    *x = [x[0] + r, x[1] + im];
                }
            }
            width *= 2;
        }
        if inverse {
            for x in input.iter_mut().flatten() {
                *x /= n as f64;
            }
        }
    }
}

/// In-place complex transform. The inverse includes 1/N scaling.
pub fn fft(input: &mut [[f64; 2]], inverse: bool) -> Result<()> {
    if !input.len().is_power_of_two() {
        return Err(Error::new(
            "E_RANGE",
            "fft",
            "Expected a nonzero power-of-two length",
        ));
    }
    if input.len() > 1 {
        Plan::new(input.len()).transform(input, inverse);
    }
    Ok(())
}

const N: usize = 4096;
const BANDS: usize = 31;
const BARK: [f64; 25] = [
    0., 100., 200., 300., 400., 510., 630., 770., 920., 1080., 1270., 1480., 1720., 2000., 2320.,
    2700., 3150., 3700., 4400., 5300., 6400., 7700., 9500., 12000., 15500.,
];

#[derive(Clone, Copy, Default)]
struct Level {
    power: f64,
    side: f64,
}
#[derive(Clone)]
struct Window {
    bark: [f64; 24],
    total: f64,
}
struct Spectrum {
    plan: Plan,
    window: Vec<f64>,
    centers: [f64; BANDS],
    bands: Vec<(usize, usize)>,
    scale: f64,
    scratch: Vec<Complex>,
}

impl Spectrum {
    fn new(rate: u32) -> Self {
        let centers = std::array::from_fn(|i| 1000. * pow(10., (i as f64 - 17.) / 10.));
        let edges = centers.map(|v| v * pow(10., 0.05));
        let bands = (0..N / 2 + 1)
            .map(|i| {
                let hz = i as f64 * rate as f64 / N as f64;
                let third = edges.partition_point(|&v| v < hz);
                let bark = BARK[1..].partition_point(|&v| v <= hz);
                (third, bark)
            })
            .collect();
        let window: Vec<_> = (0..N)
            .map(|i| 0.5 - 0.5 * cos(2. * PI * i as f64 / N as f64))
            .collect();
        let scale = 1. / (window.iter().map(|w| w * w).sum::<f64>() * N as f64);
        Self {
            plan: Plan::new(N),
            window,
            centers,
            bands,
            scale,
            scratch: vec![[0.; 2]; N],
        }
    }

    fn scan(&mut self, pcm: &[Stereo]) -> ([Level; BANDS], Vec<Window>) {
        let mut levels = [Level::default(); BANDS];
        let mut windows = Vec::new();
        // Center the first window on frame 0 so short sounds and early
        // transients are represented rather than multiplied by a zero edge.
        for center in (0..pcm.len()).step_by(N / 2) {
            self.scratch.fill([0.; 2]);
            let start = center.saturating_sub(N / 2);
            let end = pcm.len().min(center + N / 2);
            let skip = (N / 2).saturating_sub(center);
            for (k, &f) in pcm[start..end].iter().enumerate() {
                self.scratch[k + skip] = f.map(|x| x as f64 * self.window[k + skip]);
            }
            self.plan.transform(&mut self.scratch, false);
            let mut band = Window {
                bark: [0.; 24],
                total: 0.,
            };
            for i in 1..=N / 2 {
                // For FFT(L+iR), recover L and R by conjugate symmetry.
                let [a, b] = self.scratch[i];
                let [c, d] = self.scratch[N - i];
                let (lr, li, rr, ri) = ((a + c) * 0.5, (b - d) * 0.5, (b + d) * 0.5, (c - a) * 0.5);
                let scale = if i == N / 2 {
                    0.5 * self.scale
                } else {
                    self.scale
                };
                let power = (lr * lr + li * li + rr * rr + ri * ri) * scale;
                let side = ((lr - rr) * (lr - rr) + (li - ri) * (li - ri)) * scale * 0.5;
                let (third, bark) = self.bands[i];
                if third < BANDS {
                    levels[third].power += power;
                    levels[third].side += side;
                }
                if bark < 24 {
                    band.bark[bark] += power;
                    band.total += power;
                }
            }
            windows.push(band);
        }
        (levels, windows)
    }

    fn describe(&mut self, pcm: &[Stereo]) -> (Vec<Value>, f64) {
        let (levels, windows) = self.scan(pcm);
        let mut slope = [0.; 5];
        let bands = levels
            .into_iter()
            .zip(self.centers)
            .map(|(level, hz)| {
                let energy = db(level.power / windows.len().max(1) as f64);
                let width = (level.side / max(level.power, 1e-16)).sqrt();
                if energy > -100. {
                    let x = log2(hz / 1000.);
                    slope[0] += 1.;
                    slope[1] += x;
                    slope[2] += energy;
                    slope[3] += x * x;
                    slope[4] += x * energy;
                }
                json!({"center_hz":hz,"dbfs":energy,"width":width})
            })
            .collect();
        let [n, x, y, xx, xy] = slope;
        let tilt = if n > 1. {
            (n * xy - x * y) / (n * xx - x * x)
        } else {
            0.
        };
        (bands, tilt)
    }
}

fn overlap(a: &[Window], b: &[Window]) -> (f64, usize, usize) {
    let mut worst = (0., 0, 0);
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x.total < 1e-10 || y.total < 1e-10 {
            continue;
        }
        let mut shared = 0.;
        let mut loudest = 0.;
        let mut index = 0;
        for (j, (&u, &v)) in x.bark.iter().zip(&y.bark).enumerate() {
            let common = min(u, v);
            shared += common;
            if common > loudest {
                loudest = common;
                index = j;
            }
        }
        let weight = min(1., (shared * 1000.).sqrt());
        let score = 2. * shared / (x.total + y.total) * weight;
        if score > worst.0 {
            worst = (score, i * N / 2, index);
        }
    }
    worst
}

pub fn analyze(rate: u32, pcm: &[Stereo], stems: &BTreeMap<String, Vec<Stereo>>) -> Value {
    if !valid_rate(rate) {
        return json!({"error":"unsupported sample rate"});
    }
    let _guard = alujo_dsp::environment::AudioFp::enter();
    let mut report = super::measure(rate, pcm);
    let mut findings = vec![];
    if let Some(i) = pcm
        .iter()
        .position(|s| s.iter().any(|&v| !(-1. < v && v < 1.)))
    {
        findings.push(json!({"finding":"clipping","frame":i,"severity":1.0,"message":"A master sample reached full scale. Reduce the output gain."}));
    } else if report["true_peak_dbtp"].as_f64().is_some_and(|p| p > 0.) {
        findings.push(json!({"finding":"intersample_peak","severity":1.0,"message":"True peak exceeds 0 dBTP between samples."}));
    }
    let (mut left, mut right, mut cross) = (0., 0., 0.);
    for &[l, r] in pcm {
        let (l, r) = (l as f64, r as f64);
        left += l * l;
        right += r * r;
        cross += l * r;
    }
    let correlation = cross / max((left * right).sqrt(), 1e-16);
    let total = left + right;
    let loss = if total > 0. {
        -db(0.5 + cross / total)
    } else {
        0.
    };
    if correlation < -0.2 || loss > 6. {
        findings.push(json!({"finding":"phase","frames":[0,pcm.len()],"severity":min(1.,loss/12.),"message":"The stereo signal loses energy in mono. Check channel polarity."}));
    }
    let mut spectrum = Spectrum::new(rate);
    let (bands, tilt) = spectrum.describe(pcm);
    let mut masking = vec![];
    let tracks: Vec<_> = stems
        .iter()
        .map(|(id, pcm)| (id, spectrum.scan(pcm).1))
        .collect();
    for (i, (a, left)) in tracks.iter().enumerate() {
        for (b, right) in &tracks[..i] {
            let (severity, frame, j) = overlap(left, right);
            let band_hz = [BARK[j], BARK[j + 1]];
            masking
                .push(json!({"tracks":[b,a],"severity":severity,"frame":frame,"band_hz":band_hz}));
            if severity >= 0.55 {
                findings.push(json!({"finding":"masking","tracks":[b,a],"frame":frame,"band_hz":band_hz,"severity":severity,"message":"The two tracks share a strong frequency band. Check level balance or EQ."}));
            }
        }
    }
    report["spectrum"] = json!(bands);
    report["tilt_db_octave"] = json!(tilt);
    report["stereo"] = json!({"correlation":correlation,"mono_loss_db":loss});
    report["masking"] = json!(masking);
    report["findings"] = json!(findings);
    report
}
