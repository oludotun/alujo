use super::*;
use crate::{audio, engine};
use alujo_dsp::math::wide::{exp, max, min};
use alujo_kernel::Stereo;
use std::path::Path;

pub struct Comparison {
    pub rate: u32,
    pub a: Vec<Stereo>,
    pub b: Vec<Stereo>,
    pub report: Value,
}

fn measure(rate: u32, pcm: &[Stereo]) -> Result<(f64, f64)> {
    let report = audio::measure(rate, pcm);
    if report["gated_blocks"].as_u64().unwrap_or(0) == 0 {
        return Err(bad("Cannot match silence or audio below the loudness gate"));
    }
    Ok((
        report["lufs_i"]
            .as_f64()
            .ok_or_else(|| bad("Invalid loudness"))?,
        report["true_peak_dbtp"]
            .as_f64()
            .ok_or_else(|| bad("Invalid peak"))?,
    ))
}
/// Keep both timelines intact. Apply only constant gain and verify the
/// result after gating. Do not limit, trim leading silence or stretch time.
pub fn match_levels(rate: u32, mut a: Vec<Stereo>, mut b: Vec<Stereo>) -> Result<Comparison> {
    let _fp = alujo_dsp::environment::AudioFp::enter();
    let frames = a.len().max(b.len());
    a.resize(frames, [0.; 2]);
    b.resize(frames, [0.; 2]);
    let (mut la, mut pa) = measure(rate, &a)?;
    let (mut lb, mut pb) = measure(rate, &b)?;
    let mut gains = [0., 0.];
    for _ in 0..6 {
        let target = min(min(la, lb), min(la - pa - 1.01, lb - pb - 1.01));
        for (i, (pcm, level)) in [(&mut a, la), (&mut b, lb)].into_iter().enumerate() {
            let delta = target - level;
            gains[i] += delta;
            let scale = exp(delta * std::f64::consts::LN_10 / 20.);
            for v in pcm.iter_mut().flatten() {
                *v = (*v as f64 * scale) as f32
            }
        }
        (la, pa) = measure(rate, &a)?;
        (lb, pb) = measure(rate, &b)?;
        let difference = max(la - lb, lb - la);
        if difference <= 0.1 && max(pa, pb) <= -1. {
            return Ok(Comparison {
                rate,
                a,
                b,
                report: json!({"rate":rate,"frames":frames,"lufs":[la,lb],"gain_db":gains,"true_peak_dbtp":[pa,pb],"difference_lu":difference}),
            });
        }
    }
    Err(bad("Could not verify a match within 0.1 LU"))
}
pub fn compare(root: &Path, a: &Project, b: &Project) -> Result<Comparison> {
    if a.sample_rate != b.sample_rate {
        return Err(bad("Compare versions at the same sample rate"));
    }
    match_levels(
        a.sample_rate,
        engine::render(a, root, false)?.master,
        engine::render(b, root, false)?.master,
    )
}
