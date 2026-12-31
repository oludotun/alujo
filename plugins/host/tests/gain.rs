//! Real, opt-in tests. Load only the repository's pinned gain examples.
// Control, worker and test deadlines are outside the deterministic graph.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
use alujo_plugin_bridge::*;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
const LOAD: Duration = Duration::from_secs(10);
const WAIT: Duration = Duration::from_secs(1);
const EXE: &str = env!("CARGO_BIN_EXE_alujo-plugin-host");

fn plan(env: &str, frames: usize, count: usize) -> Plan {
    let path = PathBuf::from(std::env::var_os(env).expect("set a path to the test gain library"))
        .canonicalize()
        .unwrap();
    Plan {
        rate: 48000,
        frames,
        channels: 2,
        chain: vec![
            Plugin {
                bus: 0,
                expected_latency: None,
                path,
                id: "org.rust-audio.clack.gain".into()
            };
            count
        ],
    }
}

#[test]
#[ignore = "requires ALUJO_TEST_CLAP"]
fn original_gain_at_block_boundary() {
    let mut bad = plan("ALUJO_TEST_CLAP", 128, 1);
    bad.chain[0].id = "not-the-selected-plugin".into();
    assert!(Host::start(Path::new(EXE), bad, Mode::Direct, LOAD).is_err());
    let mut wrong = plan("ALUJO_TEST_CLAP", 128, 1);
    wrong.channels = 1;
    assert!(Host::start(Path::new(EXE), wrong, Mode::Direct, LOAD).is_err());

    check_chain("ALUJO_TEST_CLAP", 0, 0);
}

#[test]
#[ignore = "requires ALUJO_TEST_OFFSETS from plugins/fixture.py"]
fn sample_accurate_automation() {
    check_chain("ALUJO_TEST_OFFSETS", 17, 31);
}

fn check_chain(key: &str, first: usize, second: usize) {
    for (frames, count) in [(64, 1), (128, 2), (480, 10), (512, 100)] {
        let p = plan(key, frames, count);
        let mut host = Host::start(Path::new(EXE), p, Mode::Direct, LOAD).unwrap();
        let input: Vec<_> = (0..frames * 2).map(|i| (i as f32 - 511.) / 1024.).collect();
        let mut output = vec![0.; input.len()];
        let a = Parameter {
            frame: first as u32,
            id: 1,
            stage: 0,
            value: 0.5,
        };
        let b = Parameter {
            frame: second as u32,
            id: 1,
            stage: (count - 1) as u32,
            value: 0.25,
        };
        let gain = if count == 1 { 0.25 } else { 0.125 };
        for i in 0..16 {
            let params = if i == 0 { &[a, b][..] } else { &[] };
            let status = host
                .process(&input, params, &mut output, Instant::now() + WAIT)
                .unwrap();
            assert_eq!(status, Status::Processed);
            for (j, (&x, &y)) in input.iter().zip(&output).enumerate() {
                let expected = if i > 0 || j % frames >= second {
                    gain
                } else if j % frames >= first {
                    0.5
                } else {
                    1.
                };
                assert_eq!(
                    y,
                    x * expected,
                    "stage count {count}, block {i}, sample {j}"
                );
            }
        }
        host.close().unwrap();
        println!(
            "{count} CLAP instances, {frames} frames, 16 sample-exact stereo blocks and clean exit"
        );
    }
}

#[test]
#[ignore = "requires ALUJO_TEST_STALLED_CLAP"]
fn interrupted_real_plugin_does_not_block_another_chain() {
    let p = plan("ALUJO_TEST_STALLED_CLAP", 128, 1);
    let mut stuck = Host::start(Path::new(EXE), p.clone(), Mode::Direct, LOAD).unwrap();
    let mut other = Host::start(Path::new(EXE), p, Mode::Direct, LOAD).unwrap();
    let dir = std::env::temp_dir().join(format!("alujo-midcall-{}", stuck.pid().unwrap()));
    std::fs::create_dir(&dir).unwrap();
    let mut output = [0.; 256];
    let mut trigger = [0.25; 256];
    let mut healthy = [0.; 256];
    assert_eq!(
        stuck
            .process(&trigger, &[], &mut output, Instant::now() + WAIT)
            .unwrap(),
        Status::Processed
    );
    trigger[63] = 0.8125;
    for i in 1..=8 {
        let status = stuck
            .process(
                &trigger,
                &[],
                &mut output,
                Instant::now() + Duration::from_millis(10),
            )
            .unwrap();
        assert_eq!(
            status,
            if i == 8 {
                Status::Suspended
            } else {
                Status::Missed(i)
            }
        );
        if i == 1 {
            assert!(output[0] > 0. && output[127] == 0.);
        } else {
            assert_eq!(output, [0.; 256]);
        }
        let v = i as f32 / 32.;
        assert_eq!(
            other
                .process(&[v; 256], &[], &mut healthy, Instant::now() + WAIT)
                .unwrap(),
            Status::Processed
        );
        assert_eq!(healthy, [v; 256]);
    }
    assert!(
        dir.join("entered").is_file(),
        "plugin did not reach the trap"
    );
    stuck.restart(true, LOAD).unwrap();
    assert_eq!(
        stuck
            .process(&[0.25; 256], &[], &mut output, Instant::now() + WAIT)
            .unwrap(),
        Status::Processed
    );
    assert_eq!(output, [0.25; 256]);
    assert_eq!(
        other
            .process(&[0.5; 256], &[], &mut healthy, Instant::now() + WAIT)
            .unwrap(),
        Status::Processed
    );
    assert_eq!(healthy, [0.5; 256]);
    std::fs::remove_file(dir.join("entered")).unwrap();
    std::fs::remove_dir(dir).unwrap();
    other.close().unwrap();
    stuck.close().unwrap();
}

#[test]
#[ignore = "requires ALUJO_TEST_STALLED_CLAP"]
fn native_graph_survives_buffered_stall() {
    use alujo_kernel::phase0::Live;
    let plan = plan("ALUJO_TEST_STALLED_CLAP", 480, 1);
    let (control, mut port) = Host::start(Path::new(EXE), plan, Mode::Direct, LOAD)
        .unwrap()
        .into_buffered()
        .unwrap();
    let dir = std::env::temp_dir().join(format!("alujo-midcall-{}", control.pid()));
    std::fs::create_dir(&dir).unwrap();
    let mut trigger = [0.25; 960];
    trigger[63] = 0.8125;
    let mut plugin = [0.; 960];
    let mut native = Live::new(48000, true);
    let mut pcm = vec![[0.; 2]; 48000];
    let mut state = port.cycle(&trigger, &[], &mut plugin);
    assert_eq!(state, Status::Priming);
    let start = Instant::now();
    while !dir.join("entered").is_file() {
        assert!(start.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(1));
    }
    for frames in pcm.chunks_mut(480) {
        native.pull(frames);
        state = port.cycle(&[0.; 960], &[], &mut plugin);
        assert_eq!(plugin, [0.; 960]);
    }
    assert_eq!(state, Status::Suspended);
    drop(control);
    std::fs::remove_file(dir.join("entered")).unwrap();
    std::fs::remove_dir(dir).unwrap();
    let mut reference = Live::new(48000, false);
    let mut expected = vec![[0.; 2]; 48000];
    for frames in expected.chunks_mut(64) {
        reference.pull(frames)
    }
    assert!(pcm.iter().any(|v| *v != [0., 0.]));
    assert_eq!(
        alujo_kernel::pcm_hash(48000, &pcm),
        alujo_kernel::pcm_hash(48000, &expected)
    );
}

#[test]
#[ignore = "requires ALUJO_TEST_CLAP"]
fn scan_edit_and_recover() {
    state_round_trip("ALUJO_TEST_CLAP", 1)
}

#[cfg(windows)]
#[test]
#[ignore = "requires ALUJO_TEST_VST_STATE from plugins/state_fixture.py"]
fn vst3_state_round_trip() {
    state_round_trip("ALUJO_TEST_VST_STATE", 0)
}

fn state_round_trip(var: &str, id: u32) {
    let mut p = plan(var, 128, 1);
    let list = Host::scan(Path::new(EXE), &p.chain[0].path).unwrap();
    let d = &list[0];
    if id == 1 {
        assert_eq!(d.id, p.chain[0].id);
    }
    p.chain[0].id = d.id.clone();
    assert!(d.state);
    assert_eq!(d.params[0].id, id);
    let mut h = Host::start(Path::new(EXE), p, Mode::Direct, LOAD).unwrap();
    let set = |h: &mut Host, v: Option<f64>, expected: f32| {
        let mut out = [0.; 256];
        let events = v.map(|value| Parameter {
            frame: 0,
            stage: 0,
            id,
            value,
        });
        assert_eq!(
            h.process(
                &[1.; 256],
                events.as_slice(),
                &mut out,
                Instant::now() + WAIT
            )
            .unwrap(),
            Status::Processed
        );
        assert!(
            out.iter().all(|x| (*x - expected).abs() < 1e-6),
            "{:?}",
            &out[..3]
        );
    };
    set(&mut h, Some(0.25), 0.25);
    let data = h.save().unwrap();
    set(&mut h, Some(0.75), 0.75);
    h.restore(&data).unwrap();
    set(&mut h, None, 0.25);
    h.restart(true, LOAD).unwrap();
    set(&mut h, None, 0.25);
    h.close().unwrap();
}

#[cfg(windows)]
#[test]
#[ignore = "requires ALUJO_TEST_VST3"]
fn vst3_exact_class_gain_and_invalid_class() {
    let mut p = plan("ALUJO_TEST_VST3", 128, 1);
    let list = Host::scan(Path::new(EXE), &p.chain[0].path).unwrap();
    let [d] = list.as_slice() else {
        panic!("expected one effect")
    };
    assert_eq!(d.params[0].id, 0);
    assert_eq!(d.params[0].name, "Gain");
    assert!(!d.state);
    assert!(Host::start(Path::new(EXE), p.clone(), Mode::Direct, LOAD).is_err());
    p.chain[0].id = d.id.clone();
    let mut h = Host::start(Path::new(EXE), p, Mode::Direct, LOAD).unwrap();
    let mut output = [0.; 256];
    for value in [0.25, 0.5, 0.0, 1.] {
        let e = Parameter {
            stage: 0,
            frame: 0,
            id: 0,
            value,
        };
        assert_eq!(
            h.process(&[0.75; 256], &[e], &mut output, Instant::now() + WAIT)
                .unwrap(),
            Status::Processed
        );
        assert!(output.iter().all(|x| *x == 0.75 * value as f32))
    }
    h.close().unwrap()
}

#[test]
#[ignore = "requires ALUJO_TEST_SYNTH"]
fn polysynth_note_offsets_and_release() {
    let mut p = plan("ALUJO_TEST_SYNTH", 128, 1);
    let list = Host::scan(Path::new(EXE), &p.chain[0].path).unwrap();
    assert!(list[0].instrument);
    p.chain[0].id = list[0].id.clone();
    let mut host = Host::start(Path::new(EXE), p, Mode::Direct, LOAD).unwrap();
    let mut out = [0.; 256];
    let mut play = |events: &[Parameter]| {
        assert_eq!(
            host.process(&[0.; 256], events, &mut out, Instant::now() + WAIT)
                .unwrap(),
            Status::Processed
        );
        assert_eq!(out[..128], out[128..]);
        out
    };
    let start = play(&[Parameter::note(29, 60, true, 0.6, 1)]);
    assert!(start[..29].iter().all(|x| *x == 0.));
    assert!(start[29..128].iter().any(|x| x.abs() > 0.00001));
    play(&[Parameter::note(15, 60, false, 0., 1)]);
    for _ in 0..800 {
        play(&[]);
    }
    assert!(play(&[]).iter().all(|x| x.abs() < 1e-5));
}

#[cfg(windows)]
#[test]
#[ignore = "requires ALUJO_TEST_LATENCY with the dynamic VST3 fixture"]
fn rejects_uncompensated_latency_changes() {
    let mut p = plan("ALUJO_TEST_LATENCY", 128, 1);
    let desc = Host::scan(Path::new(EXE), &p.chain[0].path)
        .unwrap()
        .remove(0);
    p.chain[0].id = desc.id;
    p.chain[0].expected_latency = Some(desc.latency);
    assert_eq!(desc.latency, 0);
    let mut h = Host::start(Path::new(EXE), p.clone(), Mode::Direct, LOAD).unwrap();
    let state = [8u32.to_le_bytes().as_slice(), &0.5f64.to_le_bytes()].concat();
    assert!(
        h.restore(&state).is_err(),
        "state shifted latency by 37 frames"
    );
    let mut h = Host::start(Path::new(EXE), p, Mode::Direct, LOAD).unwrap();
    let mut out = [1.; 256];
    let event = Parameter {
        frame: 0,
        stage: 0,
        id: 0,
        value: 0.5,
    };
    let status = h
        .process(&[1.; 256], &[event], &mut out, Instant::now() + WAIT)
        .unwrap();
    assert_ne!(status, Status::Processed);
    assert_eq!(out, [0.; 256]);
}
