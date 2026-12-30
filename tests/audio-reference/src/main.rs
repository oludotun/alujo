//! An independent integrated-loudness check. WAV arguments are local only.
//! Without arguments, generate deterministic synthetic calibration tones.
use alujo_dsp::math::wide::{pow, sin};
use alujo_studio::audio::{measure, read};
use ebur128::{EbuR128, Mode};
use std::{f64::consts::TAU, path::Path};

fn compare(label: &str, rate: u32, pcm: &[[f32; 2]], range: Option<f64>) {
    let mut reference = EbuR128::new(2, rate, Mode::I | Mode::LRA).unwrap();
    reference.add_frames_f32(pcm.as_flattened()).unwrap();
    let expected = reference.loudness_global().unwrap();
    let ours = measure(rate, pcm);
    let lufs = ours["lufs_i"].as_f64().unwrap();
    let lra = ours["lra_lu"].as_f64().unwrap();
    let reference_lra = reference.loudness_range().unwrap();
    let delta = expected - lufs;
    println!("{label}\t{rate}\t{expected:.8}\t{lufs:.8}\t{delta:.8}\t{reference_lra:.5}\t{lra:.5}");
    if expected.is_finite() {
        assert!(
            (-0.1..=0.1).contains(&delta),
            "integrated loudness mismatch on {label}"
        );
    } else {
        assert_eq!(
            ours["gated_blocks"], 0,
            "unexpected programme energy on {label}"
        );
    }
    if let Some(target) = range {
        assert!(
            (-0.1..=0.1).contains(&(target - lra)),
            "LRA mismatch on {label}"
        );
        assert!(
            (-0.1..=0.1).contains(&(reference_lra - lra)),
            "LRA reference mismatch on {label}"
        );
    }
}

fn tones(rate: u32, hz: f64, seconds: usize, levels: &[f64]) -> Vec<[f32; 2]> {
    let mut signal = Vec::with_capacity(seconds * levels.len() * rate as usize);
    for &db in levels {
        let gain = pow(10., db / 20.);
        for _ in 0..seconds {
            for i in 0..rate {
                signal.push([(gain * sin(TAU * hz * i as f64 / rate as f64)) as f32; 2]);
            }
        }
    }
    signal
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1).peekable();
    println!("signal\trate\tebur_i\talujo_i\tdelta_lu\tebur_lra\talujo_lra");
    if args.peek().is_some() {
        for name in args {
            let (rate, pcm) = read(Path::new(&name))?;
            compare(&name.to_string_lossy(), rate, &pcm, None);
        }
        return Ok(());
    }
    for rate in [44100, 48000, 96000] {
        for (label, hz, levels) in [
            ("alignment", 1000., &[-23.; 20][..]),
            (
                "gating",
                1000.,
                &[
                    -90., -90., -60., -60., -23., -23., -23., -23., -60., -60., -90., -90.,
                ][..],
            ),
            ("bass", 55., &[-30.; 4][..]),
            ("treble", 11700., &[-19.; 4][..]),
            (
                "range",
                1000.,
                &[
                    -20., -20., -20., -20., -20., -20., -20., -20., -35., -35., -35., -35., -35.,
                    -35., -35., -35.,
                ][..],
            ),
        ] {
            compare(label, rate, &tones(rate, hz, 1, levels), None);
        }
    }
    // Synthetic cases following the tone descriptions in EBU Tech 3342
    // Table 1. No third-party programme recordings are included.
    for (name, levels, expected) in [
        ("lra1", &[-20., -30.][..], 10.),
        ("lra2", &[-20., -15.][..], 5.),
        ("lra3", &[-40., -20.][..], 20.),
        ("lra4", &[-50., -35., -20., -35., -50.][..], 15.),
    ] {
        compare(
            name,
            48000,
            &tones(48000, 1000., 20, levels),
            Some(expected),
        );
    }
    Ok(())
}
