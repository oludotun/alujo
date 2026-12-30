use super::*;
use crate::model::Map;
const RATE: f64 = 48000.;

fn eq() -> Device {
    Device {
        kind: "eq".into(),
        ..Default::default()
    }
}

#[test]
fn low_and_high_shelf_impulse_responses() {
    // Evaluate DC, the requested frequency and Nyquist directly from
    // the impulse response. No SVF coefficients enter the reference.
    let mut largest = 0.;
    for (shape, band) in [(1, 1), (2, 8)] {
        for gain in [-12., 6.] {
            for hz in [120., 1000., 18000.] {
                let mut d = eq();
                d.params = Map::from([
                    (format!("band{band}_db"), gain),
                    (format!("band{band}_hz"), hz),
                    (format!("band{band}_type"), f64::from(shape)),
                ]);
                let mut fx = Fx::new(&d, RATE, 120.);
                let mut dc = 0.;
                let mut nyquist = 0.;
                let mut re = 0.;
                let mut im = 0.;
                for n in 0..8192 {
                    let input = if n == 0 { [1., 0.] } else { [0.; 2] };
                    let out = fx.process(input, input, n);
                    assert_eq!(out[1], 0.);
                    let y = f64::from(out[0]);
                    dc += y;
                    nyquist += if n % 2 == 0 { y } else { -y };
                    let angle = TAU * hz * (n as f64) / RATE;
                    re += cos(angle) * y;
                    im += sin(angle) * y;
                }
                let target = if shape == 1 {
                    [gain, gain * 0.5, 0.]
                } else {
                    [0., gain * 0.5, gain]
                };
                for (actual, expected) in [dc, (re * re + im * im).sqrt(), nyquist]
                    .into_iter()
                    .zip(target)
                {
                    let err = abs(20. * ln(actual) / ln(10.) - expected);
                    largest = max(largest, err);
                    assert!(
                        err < 0.001,
                        "shape {shape}, gain {gain}, hz {hz}, error {err}"
                    );
                }
            }
        }
    }
    println!("Largest shelf error {largest:.8} dB");
}

#[test]
fn incremental_updates_match_full_reconfiguration_every_sample() {
    let mut d = eq();
    let mut reference = Fx::new(&d, RATE, 120.);
    let mut fast = Fx::new(&d, RATE, 120.);
    for n in 0..2048 {
        let t = n as f64 / 2048.;
        for (name, value) in [
            ("band1_db", 6. - 12. * t),
            ("band1_type", 1.),
            ("band3_hz", 20. + 22000. * t),
            ("band3_db", if n % 11 == 0 { 0. } else { 5. }),
            ("band8_db", -3.),
            ("band8_q", 0.2 + 6. * t),
            ("band8_type", if n % 128 < 64 { 2. } else { 0. }),
            ("mix", t),
        ] {
            d.params.insert(name.into(), value);
            fast.automate_eq(EqControl::parse(name), value);
        }
        reference.configure(&d, 120.);
        let x = [sin(500. * t) as f32, cos(350. * t) as f32];
        assert_eq!(fast.process(x, x, n), reference.process(x, x, n));
    }
}

#[test]
fn legacy_compressor_matches_log_domain_detector_around_knee() {
    for knee in [0., 3., 9.] {
        let mut d = Device {
            kind: "compressor".into(),
            ..Default::default()
        };
        d.params.insert("knee_db".into(), knee);
        let mut fx = Fx::new(&d, RATE, 120.);
        let mut gain = 1.;
        for n in 0..10001 {
            let level = db(-18. - knee * 0.5 + (n as f64 - 5000.) * 0.005) as f32;
            let x = [level; 2];
            let over = 20. * ln(max(f64::from(level), 1e-10)) / ln(10.) + 18.;
            let target = db(-gain_reduction(over, 0.75, knee));
            gain = blend(
                gain,
                target,
                coeff(if target < gain { 6. } else { 130. }, RATE),
            );
            let sample = f64::from(level);
            let expected = blend(sample, sample * gain, 1.) as f32;
            assert_eq!(fx.process(x, x, n), [expected; 2]);
        }
    }
}
