use alujo_kernel::{pcm_hash, phase0::*, trace::*};
fn config() -> Settings {
    Settings {
        rate: 48000,
        workers: 1,
        simd: false,
        device: 64,
    }
}

#[test]
fn signal_is_finite_audible_and_unclipped() {
    let frames = 48000 * 2 + 17;
    let samples = render(config(), frames, &mut Trace::default());
    let hash = pcm_hash(48000, &samples);
    assert!(
        samples
            .iter()
            .flatten()
            .all(|&v| v.is_finite() && (-1.0..1.0).contains(&v))
    );
    let power = samples
        .iter()
        .flatten()
        .map(|&s| s as f64 * s as f64)
        .sum::<f64>()
        / (frames * 2) as f64;
    assert!((0.0001..0.25).contains(&power));
    assert!(samples.iter().any(|s| s[0] != s[1]));
    let parallel = render(
        Settings {
            workers: 8,
            simd: true,
            device: 441,
            ..config()
        },
        frames,
        &mut Trace::default(),
    );
    assert_eq!(hash, pcm_hash(48000, &parallel));
}

#[test]
fn isolate_a_bit_flip_and_dump_replay() {
    let mut trace = Trace {
        enabled: true,
        ..Default::default()
    };
    render(config(), 512, &mut trace);
    let mut original = vec![];
    trace.write(&mut original, NODES).unwrap();
    let t = Target {
        block: 3,
        node: NODES - 2,
    };
    let mut altered = trace.hashes[t.block * NODES + t.node].as_bytes().to_owned();
    altered[0] ^= 1;
    trace.hashes[t.block * NODES + t.node] = altered.into();
    let mut other = vec![];
    trace.write(&mut other, NODES).unwrap();
    assert_eq!(compare(&original[..], &other[..]).unwrap(), Some(t));
    let mut replay = Trace {
        target: Some(t),
        ..Default::default()
    };
    render(config(), 256, &mut replay);
    let dump = replay.dump.unwrap();
    assert!(dump.contains("send=") && dump.contains("lines:"));
}
