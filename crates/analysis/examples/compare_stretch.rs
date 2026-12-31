//! Compare the production renderer with the upstream executable on identical PCM.
//! Usage: compare_stretch PATH_TO_ORACLE NEW_DIRECTORY [48_KHZ_WAV]
use alujo_analysis::audio::{fft, read, warp::stretch, write};
use alujo_dsp::{
    Stereo,
    math::wide::{cos, ln, max, sin},
    random::philox,
};
use alujo_model::model::Warp;
use std::{f64::consts::TAU, fs, io::Write, path::PathBuf, process::Command};

fn stimulus() -> Vec<Stereo> {
    (0..48000)
        .map(|i| {
            let t = i as f64 / 48000.;
            let noise = philox(172, 0, i, 0);
            [0, 1].map(|c| {
                let r = noise[c] as f64 / 4294967296. - 0.5;
                let transient = if i % 7319 < 240 { 0.32 } else { 0.01 };
                (0.15 * sin(TAU * (92. * t + 1090. * t * t) + c as f64 * 0.47)
                    + 0.12 * cos(TAU * 432. * t)
                    + r * transient) as f32
            })
        })
        .collect()
}
fn distance(a: &[Stereo], b: &[Stereo]) -> (f64, f64) {
    const N: usize = 2048;
    let mut error = 0.;
    let mut reference = 0.;
    let mut diff = 0.;
    let mut rms = 0.;
    for (u, v) in a.iter().flatten().zip(b.iter().flatten()) {
        let d = f64::from(*u) - f64::from(*v);
        diff += d * d;
        rms += f64::from(*v) * f64::from(*v);
    }
    let mut x = vec![[0.; 2]; N];
    let mut y = x.clone();
    let window = (0..N)
        .map(|i| 0.5 - 0.5 * cos(TAU * i as f64 / N as f64))
        .collect::<Vec<_>>();
    for i in (0..a.len()).step_by(N / 4) {
        for c in 0..2 {
            for j in 0..N {
                let idx = (i + j).wrapping_sub(N / 2);
                x[j] = [a.get(idx).map_or(0., |s| s[c] as f64) * window[j], 0.];
                y[j] = [b.get(idx).map_or(0., |s| s[c] as f64) * window[j], 0.];
            }
            fft(&mut x, false).unwrap();
            fft(&mut y, false).unwrap();
            for k in 0..=N / 2 {
                let mag = |[r, i]: [f64; 2]| (r * r + i * i).sqrt();
                let d = mag(x[k]) - mag(y[k]);
                error += d * d;
                reference += mag(y[k]) * mag(y[k]);
            }
        }
    }
    (
        (error / max(reference, 1e-30)).sqrt(),
        10. * ln(max(diff, 1e-30) / max(rms, 1e-30)) / std::f64::consts::LN_10,
    )
}

fn main() {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let exe = args.next().expect("reference executable");
    let dir = args.next().expect("new output directory");
    let custom = args.next();
    let x = if let Some(path) = &custom {
        let (rate, x) = read(path).unwrap();
        assert_eq!(rate, 48000);
        x
    } else {
        stimulus()
    };
    assert!(x.len() >= 4096);
    fs::create_dir(&dir).unwrap();
    let src = dir.join("input.f32");
    let dest = dir.join("output.f32");
    let mut file = std::io::BufWriter::new(fs::File::create_new(&src).unwrap());
    for s in x.iter().flatten() {
        file.write_all(&s.to_le_bytes()).unwrap();
    }
    file.flush().unwrap();
    drop(file);
    println!("duration_pct,pitch_cents,formant_cents,preserve,relative_spectral_error,residual_db");
    let mut results = vec![];
    for (percent, pitch, formant, preserve) in [
        (80, 0, 0, false),
        (90, 0, 0, false),
        (100, 0, 0, false),
        (110, 0, 0, false),
        (125, 0, 0, false),
        (110, 300, 0, false),
        (110, 300, 0, true),
        (110, 0, -200, false),
    ] {
        let n = x.len() * percent / 100;
        let w = Warp {
            mode: "full".into(),
            markers: vec![[0, 0], [x.len(), n]],
            pitch_cents: pitch,
            formant_cents: formant,
            preserve_formants: preserve,
            ..Default::default()
        };
        let rust = stretch(&x, 48000, &w).unwrap();
        assert!(
            Command::new(&exe)
                .arg(&src)
                .arg(&dest)
                .args([
                    x.len().to_string(),
                    n.to_string(),
                    pitch.to_string(),
                    formant.to_string(),
                    u8::from(preserve).to_string()
                ])
                .status()
                .unwrap()
                .success()
        );
        let buf = fs::read(&dest).unwrap();
        assert_eq!(buf.len(), n * 8);
        let cpp = buf
            .chunks_exact(8)
            .map(|s| [0, 4].map(|j| f32::from_le_bytes(s[j..j + 4].try_into().unwrap())))
            .collect::<Vec<_>>();
        let (err, residual) = distance(&rust, &cpp);
        println!("{percent},{pitch},{formant},{preserve},{err:.9},{residual:.3}");
        assert!(err.is_finite() && residual.is_finite());
        results.push(err);
        if custom.is_some() {
            let name = format!("{percent}-{pitch}-{formant}-{preserve}");
            write(&dir.join(format!("{name}-rust.wav")), 48000, &rust, 32, 0).unwrap();
            write(&dir.join(format!("{name}-cpp.wav")), 48000, &cpp, 32, 0).unwrap();
        }
    }
    if custom.is_none() {
        assert!(
            results.iter().all(|e| *e < 0.01),
            "spectral regression: {results:?}"
        );
    }
}
