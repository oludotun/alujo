use super::{dsp::*, *};
use alujo_dsp::{
    math::wide::{clamp, ln, max, min, sin, tan},
    random::philox,
};
use alujo_time::PPQ;
use std::{
    f64::consts::{PI, TAU},
    fs,
    path::PathBuf,
};

/// Each test owns only a unique directory it created.
struct Fixture {
    root: PathBuf,
    project: Project,
    asset: String,
}
impl Fixture {
    fn new(name: &str, pcm: Vec<Stereo>) -> Self {
        let mut project = Project::default();
        let asset = crate::pcm_hash(project.sample_rate, &pcm).to_string();
        let root = std::env::temp_dir().join(format!("alujo-{}-{name}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("assets")).unwrap();
        crate::audio::write(
            &root.join("assets").join(format!("{asset}.wav")),
            project.sample_rate,
            &pcm,
            32,
            0,
        )
        .unwrap();
        project.assets.insert(
            asset.clone(),
            Asset {
                frames: pcm.len(),
                ..Default::default()
            },
        );
        project.contents.insert(
            "cnt_sound".into(),
            Content {
                asset: Some(asset.clone()),
                ..Default::default()
            },
        );
        Self {
            root,
            project,
            asset,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn delay_impulse_and_fractional_interpolation() {
    for len in [0, 1, 63, 64, 65, 239] {
        let mut d = Delay::new(len);
        for i in 0..len + 65 {
            let signal = if i == 0 { 1. } else { 0. };
            let out = d.process([signal; 2]);
            assert_eq!(out, [if i == len { 1. } else { 0. }; 2]);
        }
    }
    let mut d = Delay::new(8);
    for i in 0..10 {
        d.process([i as f32; 2]);
    }
    assert_eq!(d.read(2.25, 1), 7.75);
    assert_eq!(
        sinc(&[[0.125; 2]; 32], 7.137, 1.25, None, false),
        [0.125; 2]
    );
}

#[test]
fn fifty_routes_compensate_all_lookahead_paths() {
    let mut pcm = vec![[0.; 2]; 600];
    pcm[70] = [0.125; 2];
    let fixture = Fixture::new("routes", pcm);
    for seed in 0..50 {
        let mut p = fixture.project.clone();
        let choices = philox(45, 17, seed, 0);
        let mut peak = 0.375;
        p.tracks.insert(
            "trk_bus".into(),
            Track {
                kind: "group".into(),
                ..Default::default()
            },
        );
        for (i, n) in choices.into_iter().take(3).enumerate() {
            let id = format!("trk_{i}");
            let target = if n % 2 == 0 { "trk_bus" } else { "master" };
            let key = format!("dev_{i}");
            p.tracks.insert(
                id.clone(),
                Track {
                    chain: vec![key.clone()],
                    output: target.into(),
                    ..Default::default()
                },
            );
            p.devices.insert(
                key,
                Device {
                    kind: "compressor".into(),
                    params: Map::from([
                        ("lookahead_ms".into(), (n % 101) as f64 * 0.1),
                        ("ratio".into(), 1.),
                    ]),
                    sidechain: if i == 2 { Some("trk_0".into()) } else { None },
                    ..Default::default()
                },
            );
            p.clips.insert(
                format!("clp_{i}"),
                Clip {
                    track: id,
                    content: "cnt_sound".into(),
                    length: PPQ / 20,
                    ..Default::default()
                },
            );
        }
        if choices[3].is_multiple_of(2) {
            p.sends.insert(
                "snd_feed".into(),
                Send {
                    from: "trk_1".into(),
                    to: "trk_bus".into(),
                    pre: true,
                    ..Default::default()
                },
            );
            peak += 0.125;
        }
        p.devices.insert(
            "dev_master".into(),
            Device {
                kind: "limiter".into(),
                ..Default::default()
            },
        );
        p.master.push("dev_master".into());
        let result = render(&p, &fixture.root, true).unwrap();
        for (i, x) in result.master.iter().enumerate() {
            assert_eq!(
                *x,
                [if i == 70 { peak } else { 0. }; 2],
                "seed {seed} at {i}"
            );
        }
        assert_eq!(result.stems["trk_2"][70], [0.125; 2]);
    }
}

#[test]
fn ramp_loop_and_automation_land_at_hand_computed_frames() {
    let mut fixture = Fixture::new("ramp", vec![[0.5; 2]; 1024]);
    let p = &mut fixture.project;
    p.tempo = vec![
        Tempo {
            linear: true,
            ..Default::default()
        },
        Tempo {
            at: 2 * PPQ,
            bpm: alujo_time::MicroBpm::from_bpm(240.),
            linear: false,
            ..Default::default()
        },
    ];
    p.tracks.insert("trk_a".into(), Track::default());
    p.clips.insert(
        "clp_a".into(),
        Clip {
            track: "trk_a".into(),
            content: "cnt_sound".into(),
            length: 4 * PPQ,
            loop_ticks: Some(PPQ),
            ..Default::default()
        },
    );
    p.lanes.insert(
        "lan_a".into(),
        Lane {
            target: "trk_a".into(),
            param: "pan".into(),
            points: vec![
                Point::default(),
                Point {
                    at: PPQ * 2,
                    value: 1.,
                },
            ],
        },
    );
    let frames = render(p, &fixture.root, false).unwrap().master;
    // Integral of 60 / (120 + 60*beat) from beat 0 to 1 or 2.
    for index in [0, 19462, 33271, 45271] {
        if index != 0 {
            assert_eq!(frames[index - 1], [0.; 2]);
        }
        assert_eq!(frames[index][1], 0.5);
    }
    assert!(frames[33271][0] < 1e-7);
    p.clips.get_mut("clp_a").unwrap().offset = 128;
    let frames = render(p, &fixture.root, false).unwrap().master;
    assert_eq!(frames[823][1], 0.5);
    assert_eq!(frames[824][1], 0.);
}

#[test]
fn live_patch_smooths_level_and_mute_over_five_milliseconds() {
    let mut f = Fixture::new("patch", vec![[0.5; 2]; 4096]);
    let p = &mut f.project;
    p.tracks.insert("trk_a".into(), Track::default());
    p.clips.insert(
        "clp_a".into(),
        Clip {
            track: "trk_a".into(),
            content: "cnt_sound".into(),
            length: PPQ,
            ..Default::default()
        },
    );
    let mut live = Live::prepare(p, &f.root).unwrap();
    let mut block = [[0.; 2]; 256];
    live.pull(&mut block);
    assert_eq!(block[255], [0.5; 2]);
    p.tracks.get_mut("trk_a").unwrap().gain_db = -20.;
    assert!(live.patch_mix(p));
    live.pull(&mut block);
    assert!(abs(f64::from(block[119][0]) - 0.275) < 1e-6);
    assert_eq!(block[239], [0.05; 2]);
    p.tracks.get_mut("trk_a").unwrap().mute = true;
    assert!(live.patch_mix(p));
    live.pull(&mut block);
    assert_eq!(block[119], [0.025; 2]);
    assert_eq!(block[239], [0.; 2]);
    p.tracks.get_mut("trk_a").unwrap().solo = true;
    assert!(!live.patch_mix(p));
}
#[test]
fn delay_echo_uses_the_arriving_tempo() {
    let mut pcm = vec![[0.; 2]; 48000];
    pcm[25000] = [0.5; 2];
    let mut f = Fixture::new("sync", pcm);
    let p = &mut f.project;
    p.tracks.insert(
        "trk_a".into(),
        Track {
            chain: vec!["dev_fx".into()],
            ..Default::default()
        },
    );
    p.devices.insert(
        "dev_fx".into(),
        Device {
            kind: "delay".into(),
            params: Map::from([
                ("beats".into(), 0.5),
                ("mix".into(), 1.),
                ("feedback".into(), 0.),
            ]),
            ..Default::default()
        },
    );
    p.clips.insert(
        "clp_a".into(),
        Clip {
            track: "trk_a".into(),
            content: "cnt_sound".into(),
            length: 4 * PPQ,
            ..Default::default()
        },
    );
    p.tempo.push(Tempo {
        at: PPQ,
        bpm: alujo_time::MicroBpm::from_bpm(240.),
        linear: false,
        ..Default::default()
    });
    let y = render(p, &f.root, false).unwrap().master;
    assert_eq!(y[31000], [0.5; 2]);
    assert_eq!(y[37000], [0.; 2]);
}
#[test]
fn sampler_layers_choke_loop_rr_and_pad_bus() {
    let mut fixture = Fixture::new("pads", vec![[0.125; 2]; 512]);
    let p = &mut fixture.project;
    p.tracks.insert(
        "trk_a".into(),
        Track {
            chain: vec!["dev_a".into()],
            ..Default::default()
        },
    );
    p.tracks.insert(
        "trk_bus".into(),
        Track {
            kind: "group".into(),
            ..Default::default()
        },
    );
    let base = Region {
        asset: fixture.asset.clone(),
        root: 60,
        lo: 60,
        hi: 60,
        loop_start: Some(20),
        loop_end: Some(120),
        choke: 1,
        bus: Some("trk_bus".into()),
        ..Default::default()
    };
    p.devices.insert(
        "dev_a".into(),
        Device {
            kind: "drums".into(),
            regions: vec![
                Region {
                    vel_hi: 79,
                    pan: -1.,
                    ..base.clone()
                },
                Region {
                    vel_lo: 80,
                    round_robin: 1,
                    pan: 1.,
                    ..base.clone()
                },
                Region {
                    vel_lo: 80,
                    round_robin: 2,
                    pan: 0.,
                    ..base
                },
            ],
            ..Default::default()
        },
    );
    p.contents.insert(
        "cnt_drums".into(),
        Content {
            notes: [0.5, 1., 1.]
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    (
                        format!("not_{i}"),
                        Note {
                            velocity: v,
                            at: i as i64 * PPQ / 8,
                            ..Default::default()
                        },
                    )
                })
                .collect(),
            ..Default::default()
        },
    );
    p.clips.insert(
        "clp_k".into(),
        Clip {
            track: "trk_a".into(),
            content: "cnt_drums".into(),
            length: PPQ / 2,
            ..Default::default()
        },
    );
    let output = render(p, &fixture.root, true).unwrap();
    assert!(output.stems["trk_a"].iter().all(|v| v == &[0.; 2]));
    assert_eq!(output.stems["trk_bus"], output.master);
    for (i, frame) in output.master.iter().enumerate() {
        let expected = match i {
            0..3000 => [0.0625, 0.],
            3000..6000 => [0., 0.125],
            _ => [0.125, 0.125],
        };
        for ch in 0..2 {
            assert!(abs((frame[ch] - expected[ch]) as f64) < 1e-6, "frame {i}");
        }
    }
}

#[test]
fn transfer_and_recycle() {
    let mut fixture = Fixture::new("transfer", vec![[0.25; 2]; 16]);
    let p = &mut fixture.project;
    for i in 0..9 {
        p.tracks.insert(
            format!("trk_{i}"),
            Track {
                output: if i < 8 {
                    format!("trk_{}", i + 1)
                } else {
                    "master".into()
                },
                ..Default::default()
            },
        );
    }
    p.devices.insert(
        "dev_d".into(),
        Device {
            kind: "delay".into(),
            params: Map::from([("delay_ms".into(), 2.)]),
            ..Default::default()
        },
    );
    p.master.push("dev_d".into());
    p.clips.insert(
        "clp_test".into(),
        Clip {
            track: "trk_0".into(),
            content: "cnt_sound".into(),
            length: PPQ / 16,
            ..Default::default()
        },
    );
    let mut a = Graph::compile(p, &fixture.root, false).unwrap();
    assert_eq!(a.buffer_count(), 2);
    let mut b = Graph::compile(p, &fixture.root, false).unwrap();
    a.advance().unwrap();
    assert_eq!(b.transfer_state(&mut a), 0);
    b.advance().unwrap();
    assert_eq!(b.transfer_state(&mut a), 1);
    let wet = b.finish().unwrap().master;
    assert_eq!(wet[96], [0.0625; 2]);
    assert_eq!(wet, render(p, &fixture.root, false).unwrap().master);
    p.tracks.get_mut("trk_8").unwrap().output = "trk_0".into();
    assert_eq!(
        Graph::compile(p, &fixture.root, false).err().unwrap().code,
        "E_CYCLE"
    );
}

#[test]
fn presets_loudness() {
    let mut hashes = std::collections::BTreeSet::new();
    let mut low = 0.;
    let mut high = -200.;
    for name in presets() {
        let mut voice = synth::Voice::new(
            (
                &Device {
                    preset: Some(name.clone()),
                    ..Default::default()
                },
                &[],
            ),
            48000.,
            120.,
            0,
            60.,
            None,
            3,
        );
        let pcm: Vec<_> = (0..48000)
            .map(|i| voice.tick(i, i >= 38400).map(|x| x as f32))
            .collect();
        assert!(
            hashes.insert(crate::pcm_hash(48000, &pcm).to_string()),
            "{name}"
        );
        let level = crate::audio::measure(48000, &pcm)["lufs_i"]
            .as_f64()
            .unwrap();
        println!("{name} {level:.3} LUFS");
        low = min(low, level);
        high = max(high, level);
    }
    assert_eq!(hashes.len(), 40);
    println!("Span {:.3} LU", high - low);
    assert!(high - low <= 6.);
}

#[test]
fn response_and_compression() {
    let rate = 48000.;
    let mut worst = 0.;
    for hz in [125., 500., 1000., 2500., 5000., 10000., 14000.] {
        for (kind, key, value) in [("filter", "cutoff", 3200.), ("eq", "band5_db", 6.)] {
            let mut fx = fx::Fx::new(
                &Device {
                    kind: kind.into(),
                    params: Map::from([(key.into(), value)]),
                    ..Default::default()
                },
                rate,
                120.,
            );
            let mut energy = 0.;
            for i in 0..9600 {
                let input = [sin(TAU * hz * i as f64 / rate) as f32; 2];
                let x = fx.process(input, input, i)[0] as f64;
                if i >= 4800 {
                    energy += x * x;
                }
            }
            let expected = if kind == "filter" {
                let r = tan(PI * hz / rate) / tan(PI * value / rate);
                1. / ((1. - r * r) * (1. - r * r) + (r / 0.707) * (r / 0.707))
            } else {
                let r = tan(PI * hz / rate) / tan(PI * 1000. / rate);
                let a = db(3.);
                let square = |x: f64| x * x;
                (square(1. - r * r) + square(r * a / 0.9))
                    / (square(1. - r * r) + square(r / a / 0.9))
            };
            worst = max(worst, abs(10. * ln((energy / 2400.) / expected) / ln(10.)));
        }
    }
    println!("Largest response error {worst:.8} dB");
    assert!(worst < 0.1);
    let d = Device {
        kind: "compressor".into(),
        params: Map::from([
            ("attack_ms".into(), 0.),
            ("release_ms".into(), 0.),
            ("knee_db".into(), 0.),
        ]),
        ..Default::default()
    };
    let mut fx = fx::Fx::new(&d, rate, 120.);
    for level in -42..=0 {
        let x = [db(level as f64) as f32; 2];
        let measured = 20. * ln(fx.process(x, x, 0)[0] as f64) / ln(10.);
        let expected = level as f64 - clamp(level as f64 + 18., 0., 18.) * 0.75;
        assert!(abs(measured - expected) <= 0.2);
    }
}

#[test]
fn all_workers_match_with_sends_automation_sidechain_and_effects() {
    let mut p = crate::song::generate(513, 3, 1, 16000).unwrap();
    p.tracks.insert(
        "trk_wet".into(),
        Track {
            kind: "return".into(),
            ..Default::default()
        },
    );
    for (i, (track, kind)) in [
        ("trk_00", "saturator"),
        ("trk_01", "compressor"),
        ("trk_01", "gate"),
        ("trk_02", "eq"),
        ("trk_03", "filter"),
        ("trk_04", "utility"),
        ("trk_wet", "reverb"),
        ("master", "limiter"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("dev_fx{i}");
        p.devices.insert(
            id.clone(),
            Device {
                kind: kind.into(),
                params: Map::from([
                    ("band4_db".into(), 3.),
                    ("lookahead_ms".into(), 1.),
                    ("threshold_db".into(), -23.),
                ]),
                sidechain: if i == 1 { Some("trk_00".into()) } else { None },
                ..Default::default()
            },
        );
        if track == "master" {
            p.master.push(id);
        } else {
            p.tracks.get_mut(track).unwrap().chain.push(id);
        }
    }
    p.sends.insert(
        "snd_hall".into(),
        Send {
            from: "trk_02".into(),
            to: "trk_wet".into(),
            gain_db: -12.,
            ..Default::default()
        },
    );
    p.lanes.insert(
        "lan_mod".into(),
        Lane {
            target: "dev_04".into(),
            param: "cutoff".into(),
            points: vec![
                Point { at: 0, value: 120. },
                Point {
                    at: PPQ * 2,
                    value: 3900.,
                },
            ],
        },
    );
    let mut hashes = Vec::new();
    for workers in [1, 2, 8, 24] {
        let g = Graph::compile(&p, Path::new("."), true).unwrap();
        let r = g.finish_with_workers(workers).unwrap();
        assert!(r.master.iter().any(|x| x[0] != 0.));
        let h = std::iter::once(&r.master)
            .chain(r.stems.values())
            .chain(r.dry.values())
            .map(|x| crate::pcm_hash(16000, x))
            .collect::<Vec<_>>();
        hashes.push(h);
    }
    assert!(hashes.windows(2).all(|p| p[0] == p[1]));
    assert_eq!(
        hashes[0][0].to_string(),
        // F8 interpolation of dev_04's cutoff replaces the previous
        // 16-frame sample-and-hold in this automated fixture.
        "0ba26f104a8f48ee467b8b5017c4d4a970e821b28bcdc0710e8eaafe12cd1216"
    );
    p.lanes.clear();
    let plain = render(&p, Path::new("."), false).unwrap();
    assert_ne!(crate::pcm_hash(16000, &plain.master), hashes[0][0]);
}

#[test]
fn kit_digests() {
    let mut p = crate::song::generate(97, 1, 1, 24000).unwrap();
    let mut hashes = Vec::new();
    for preset in kits() {
        p.devices.get_mut("dev_00").unwrap().preset = Some(preset);
        let output = render(&p, Path::new("."), true).unwrap();
        let hash = crate::pcm_hash(24000, &output.dry["trk_00"]);
        hashes.push(hash.to_string());
    }
    println!("Kit digests {hashes:?}");
    assert_eq!(
        hashes,
        [
            "1399ccd354c1abb91958d884ec9ad3fb1427d4a37d97b0fc5daaca5af13b93e9",
            "245ab8925d4a5ab124d06d10a983bfc86610c95fa80441fe700a8b85eff937fc",
            "56609f0f9858948afbe6bd9096c48eddac8e47fdfa6a6396b46313c53950b3aa",
            "b502d86cc5e1cddbdef25c92af320022eb7f013b43375df98cbb69ce8e9301f2",
            "6b3e6e05af55773689d99d98f8a8699c05898bf139f4840f2152198fb937037f"
        ]
    );
}

#[test]
fn oversized_assets_fail_before_opening_files() {
    let mut p = crate::song::generate(3, 1, 1, 24000).unwrap();
    for i in 0..3 {
        p.assets.insert(
            format!("{i:064x}"),
            Asset {
                frames: 45_000_000,
                rate: 24000,
                ..Default::default()
            },
        );
    }
    let err = Graph::compile(&p, Path::new("."), false).err().unwrap();
    assert!(err.to_string().contains("sample budget"), "{err}");
}

#[test]
fn quick_chases_sustained_synth_after_meter_changes() {
    let mut p = Project {
        sample_rate: 8000,
        length: 26 * PPQ,
        ..Default::default()
    };
    p.meter.push(Meter {
        at: 16 * PPQ,
        numerator: 3,
        denominator: 4,
    });
    p.tracks.insert(
        "trk_a".into(),
        Track {
            chain: vec!["dev_a".into()],
            ..Default::default()
        },
    );
    p.devices.insert(
        "dev_a".into(),
        Device {
            params: Map::from([
                ("shape".into(), 0.),
                ("osc2_level".into(), 0.),
                ("attack_ms".into(), 20000.),
            ]),
            ..Default::default()
        },
    );
    p.devices.insert(
        "dev_lim".into(),
        Device {
            kind: "limiter".into(),
            ..Default::default()
        },
    );
    p.master.push("dev_lim".into());
    p.contents.insert(
        "cnt_a".into(),
        Content {
            notes: Map::from([(
                "not_a".into(),
                Note {
                    key: 69,
                    length: p.length,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        },
    );
    p.clips.insert(
        "clp_a".into(),
        Clip {
            content: "cnt_a".into(),
            track: "trk_a".into(),
            length: p.length,
            ..Default::default()
        },
    );
    let interval = [23 * PPQ, 24 * PPQ];
    let mut g = Graph::compile_window(&p, Path::new("."), true, Some(interval)).unwrap();
    let mut blocks = 0;
    while g.advance().unwrap() {
        blocks += 1;
    }
    // One beat into bar seven maps back to one beat into bar three.
    // Render from beat 9 through 24 and compensate 5 ms limiter latency.
    assert_eq!(blocks, (15 * 4000_usize + 40).div_ceil(crate::BLOCK));
    let quick = g.finish().unwrap();
    let full = render(&p, Path::new("."), true).unwrap();
    assert_eq!(quick.master.len(), 4000);
    assert_eq!(quick.stems["trk_a"].len(), 4000);
    assert_eq!(quick.dry["trk_a"].len(), 4000);
    assert!(quick.master.iter().any(|x| x[0] > 0.05));
    for (x, y) in quick.master.iter().zip(&full.master[92000..96000]) {
        assert!(abs(f64::from(x[0] - y[0])) < 1e-5);
    }
    // A preview can fit even though the untrimmed output would exceed the
    // offline allocation limit. Silence after the clip must stay silent.
    p.length = 2_000_000_000;
    assert!(Graph::compile(&p, Path::new("."), false).is_err());
    let late = render_quick(&p, Path::new("."), false, [p.length - PPQ, p.length]).unwrap();
    assert!(late.master.iter().all(|s| *s == [0.; 2]));
}

#[test]
fn quick_seeks_audio_and_sampler_in_absolute_time() {
    let mut fixture = Fixture::new(
        "chase",
        (0..520000).map(|i| [(i % 97) as f32 * 0.001; 2]).collect(),
    );
    let p = &mut fixture.project;
    p.length = 21 * PPQ;
    p.tracks.insert(
        "trk_clip".into(),
        Track {
            kind: "audio".into(),
            ..Default::default()
        },
    );
    p.contents.get_mut("cnt_sound").unwrap().reverse = true;
    p.clips.insert(
        "clp_clip".into(),
        Clip {
            content: "cnt_sound".into(),
            track: "trk_clip".into(),
            length: p.length,
            ..Default::default()
        },
    );
    p.tracks.insert(
        "trk_inst".into(),
        Track {
            chain: vec!["dev_inst".into()],
            ..Default::default()
        },
    );
    p.contents.insert(
        "cnt_inst".into(),
        Content {
            notes: Map::from([(
                "not_a".into(),
                Note {
                    length: p.length,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        },
    );
    p.clips.insert(
        "clp_inst".into(),
        Clip {
            content: "cnt_inst".into(),
            track: "trk_inst".into(),
            length: p.length,
            ..Default::default()
        },
    );
    p.devices.insert(
        "dev_inst".into(),
        Device {
            kind: "sampler".into(),
            regions: vec![Region {
                asset: fixture.asset.clone(),
                loop_start: Some(3),
                loop_end: Some(222),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    p.lanes.insert(
        "lan_pan".into(),
        Lane {
            target: "trk_clip".into(),
            param: "pan".into(),
            points: vec![
                Point { at: 0, value: -1. },
                Point {
                    at: p.length,
                    value: 1.,
                },
            ],
        },
    );
    let quick = render_quick(p, &fixture.root, true, [20 * PPQ, p.length]).unwrap();
    let full = render(p, &fixture.root, true).unwrap();
    assert_eq!(quick.master, &full.master[480000..]);
    for id in ["trk_clip", "trk_inst"] {
        assert_eq!(quick.stems[id], &full.stems[id][480000..]);
        assert_eq!(quick.dry[id], &full.dry[id][480000..]);
        assert!(quick.dry[id].iter().any(|x| x[0] > 0.01));
    }
}

#[test]
fn hidden_sidechain_controls_gate_without_leaking_to_mix_bus_or_shared_return() {
    let f = Fixture::new("solo-key", vec![[0.5; 2]; 2400]);
    let mut p = f.project.clone();
    for (name, kind) in [
        ("voice", "audio"),
        ("key", "audio"),
        ("bus", "group"),
        ("wet", "return"),
    ] {
        p.tracks.insert(
            format!("trk_{name}"),
            Track {
                kind: kind.into(),
                ..Default::default()
            },
        );
    }
    for (name, level) in [("voice", -24.), ("key", 0.)] {
        let track = format!("trk_{name}");
        p.tracks.get_mut(&track).unwrap().output = "trk_bus".into();
        p.sends.insert(
            format!("snd_{name}"),
            Send {
                from: track.clone(),
                to: "trk_wet".into(),
                ..Default::default()
            },
        );
        p.clips.insert(
            format!("clp_{name}"),
            Clip {
                track,
                content: "cnt_sound".into(),
                length: PPQ / 10,
                gain_db: level,
                ..Default::default()
            },
        );
    }
    p.devices.insert(
        "dev_gate".into(),
        Device {
            kind: "gate".into(),
            sidechain: Some("trk_key".into()),
            params: Map::from([
                ("threshold_db".into(), -10.),
                ("attack_ms".into(), 0.),
                ("range_db".into(), -72.),
            ]),
            ..Default::default()
        },
    );
    p.tracks
        .get_mut("trk_voice")
        .unwrap()
        .chain
        .push("dev_gate".into());
    let reference = render(&p, &f.root, true).unwrap();
    let voice = &reference.stems["trk_voice"];
    assert!(voice[200][0] > 0.02);
    p.tracks.get_mut("trk_voice").unwrap().solo = true;
    for pre in [false, true] {
        p.sends.get_mut("snd_key").unwrap().pre = pre;
        let mix = render(&p, &f.root, true).unwrap();
        for id in ["trk_voice", "trk_bus", "trk_wet"] {
            assert_eq!(&mix.stems[id], voice);
        }
        assert!(mix.stems["trk_key"].iter().all(|&x| x == [0.; 2]));
        assert!(
            mix.master
                .iter()
                .zip(voice)
                .all(|(x, v)| *x == v.map(|s| s * 2.))
        );
    }
    // An explicit mute is different from a hidden detector source.
    p.tracks.get_mut("trk_key").unwrap().mute = true;
    let muted = render(&p, &f.root, true).unwrap();
    assert!(muted.master[200][0] < 0.0001);
    // A soloed return keeps both wet feeds. Dry contributors stay silent.
    p.tracks.get_mut("trk_key").unwrap().mute = false;
    p.tracks.get_mut("trk_voice").unwrap().solo = false;
    p.tracks.get_mut("trk_wet").unwrap().solo = true;
    let wet = render(&p, &f.root, true).unwrap();
    assert_eq!(wet.master, reference.stems["trk_wet"]);
}

#[test]
fn pan_mode_automation_matches_live_and_legacy_fields_stay_absent() {
    let f = Fixture::new("pan-power", vec![[0.25, 0.5]; 2400]);
    let mut p = f.project.clone();
    p.tracks.insert(
        "trk_sample".into(),
        Track {
            kind: "audio".into(),
            ..Default::default()
        },
    );
    p.clips.insert(
        "clp_sample".into(),
        Clip {
            track: "trk_sample".into(),
            content: "cnt_sound".into(),
            length: PPQ / 10,
            ..Default::default()
        },
    );
    let fields = serde_json::json!(p);
    assert!(fields.get("pan_law").is_none());
    assert!(fields["tracks"]["trk_sample"].get("pan_mode").is_none());
    assert!(fields["tracks"]["trk_sample"].get("pan_right").is_none());
    let legacy = render(&p, &f.root, false).unwrap();
    p.pan_law = "constant_power".into();
    let power = render(&p, &f.root, false).unwrap();
    assert_eq!(
        power.master[250],
        legacy.master[250].map(|x| x * std::f32::consts::FRAC_1_SQRT_2)
    );
    let track = p.tracks.get_mut("trk_sample").unwrap();
    track.pan_mode = "dual".into();
    track.pan = 1.;
    p.lanes.insert(
        "lan_right".into(),
        Lane {
            target: "trk_sample".into(),
            param: "pan_right".into(),
            points: vec![
                Point { at: 0, value: -1. },
                Point {
                    at: PPQ / 20,
                    value: -1.,
                },
                Point {
                    at: PPQ / 10,
                    value: 1.,
                },
            ],
        },
    );
    let offline = render(&p, &f.root, false).unwrap();
    assert_eq!(offline.master[250], [0.5, 0.25]);
    let mut live = Live::prepare(&p, &f.root).unwrap();
    let mut pcm = vec![[0.; 2]; live.remaining()];
    assert_eq!(live.pull(&mut pcm), pcm.len());
    assert_eq!(pcm, offline.master);
    let mut live = Live::prepare(&p, &f.root).unwrap();
    live.gesture("trk_sample", "pan_right", 1.);
    live.pull(&mut pcm[..64]);
    assert_eq!(
        pcm[48],
        [0., 0.75],
        "a held control must override its automation"
    );
    live.end_gesture("trk_sample", "pan_right", 1.);
    live.pull(&mut pcm[64..]);
    assert_eq!(
        pcm[64..],
        offline.master[64..],
        "automation must resume at the current frame"
    );
}

#[test]
fn clip_split_polarity_envelope_and_delay_follow_render() {
    let mut f = Fixture::new(
        "phase3-null",
        (0..24000).map(|i| [(i % 97) as f32 / 128.; 2]).collect(),
    );
    let p = &mut f.project;
    p.tracks.insert(
        "trk_a".into(),
        Track {
            kind: "audio".into(),
            ..Default::default()
        },
    );
    let mut c = Clip {
        content: "cnt_sound".into(),
        track: "trk_a".into(),
        length: PPQ,
        ..Default::default()
    };
    p.clips.insert("clp_a".into(), c.clone());
    let a = render(p, &f.root, true).unwrap().dry["trk_a"].clone();
    let cut = PPQ / 3 + 17;
    p.clips.get_mut("clp_a").unwrap().length = cut;
    let mut right = c.clone();
    right.at = cut;
    right.offset = cut;
    right.length -= cut;
    p.clips.insert("clp_b".into(), right);
    assert_eq!(render(p, &f.root, true).unwrap().dry["trk_a"], a);
    p.clips.remove("clp_b");
    c.audio = Some(AudioEdit {
        invert: true,
        delay: 5,
        line: vec![
            Point { at: 0, value: 0. },
            Point {
                at: PPQ,
                value: -12.,
            },
        ],
        ..Default::default()
    });
    c.fade_in = PPQ / 2;
    c.fade_out = PPQ / 4;
    p.clips.insert("clp_a".into(), c.clone());
    let b = render(p, &f.root, true).unwrap();
    p.clips.insert("clp_a".into(), c.section(0, cut));
    p.clips.insert("clp_b".into(), c.section(cut, PPQ));
    assert_eq!(
        render(p, &f.root, true).unwrap().dry["trk_a"],
        b.dry["trk_a"]
    );
    assert_eq!(&b.dry["trk_a"][..5], &[[0.; 2]; 5]);
    assert!(b.dry["trk_a"][6][0] < 0.);
    assert!((-a[18000][0] * 0.6..a[18000][0] * 0.6).contains(&b.dry["trk_a"][18005][0]));
}
#[test]
fn warp_render_is_shared_by_live_and_offline() {
    let mut f = Fixture::new(
        "warp-modes",
        (0..4800)
            .map(|i| [sin(i as f64 * 0.1) as f32 * 0.125; 2])
            .collect(),
    );
    let p = &mut f.project;
    p.tracks.insert(
        "trk_a".into(),
        Track {
            kind: "audio".into(),
            ..Default::default()
        },
    );
    for (i, mode) in ["beats", "tones", "full", "resample"]
        .into_iter()
        .enumerate()
    {
        let mut d = p.contents["cnt_sound"].clone();
        d.warp = Some(Warp {
            mode: mode.into(),
            markers: vec![[0, 0], [2400, 2200], [4800, 5400]],
            ..Default::default()
        });
        let content = format!("cnt_{i}");
        p.contents.insert(content.clone(), d);
        p.clips.insert(
            format!("clp_{i}"),
            Clip {
                track: "trk_a".into(),
                content,
                at: i as i64 * PPQ / 4,
                length: PPQ / 4,
                ..Default::default()
            },
        );
    }
    let mix = render(p, &f.root, false).unwrap().master;
    let mut live = Live::prepare(p, &f.root).unwrap();
    let mut buf = vec![[0.; 2]; mix.len()];
    assert_eq!(live.pull(&mut buf), mix.len());
    assert_eq!(mix, buf);
    assert_eq!(
        crate::pcm_hash(p.sample_rate, &mix).to_string(),
        "cc0f2929f9d0213ad7a8fba3e3395c5dd7ac3bd7ac929221b9bc11e52c5f433c"
    );
}

#[test]
fn processed_reader_chases_warp_and_retimes_after_tempo_edit() {
    let mut f = Fixture::new(
        "processed-clip",
        (0..12000)
            .map(|i| [sin(i as f64 * 0.037) as f32 * 0.25; 2])
            .collect(),
    );
    let p = &mut f.project;
    p.tracks.insert(
        "trk_a".into(),
        Track {
            kind: "audio".into(),
            ..Default::default()
        },
    );
    p.contents.get_mut("cnt_sound").unwrap().warp = Some(Warp {
        mode: "full".into(),
        markers: vec![[0, 0], [6000, 6500], [12000, 12500]],
        ticks: vec![0, PPQ / 4, PPQ / 2],
        pitch_cents: 125,
        preserve_formants: true,
        ..Default::default()
    });
    p.clips.insert(
        "clp_a".into(),
        Clip {
            at: PPQ / 4,
            length: PPQ / 2,
            track: "trk_a".into(),
            content: "cnt_sound".into(),
            gain_db: -3.,
            fade_in: PPQ / 8,
            fade_out: PPQ / 16,
            audio: Some(AudioEdit {
                invert: true,
                delay: 7,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    for (bpm, n) in [(120., 12000), (100., 14400)] {
        p.tempo[0] =
            serde_json::from_value(serde_json::json!({"at":0,"bpm":bpm,"linear":false})).unwrap();
        let mut reader = ClipReader::open(p, &f.root, "clp_a").unwrap();
        assert_eq!(reader.frames(), n);
        let dry = render(p, &f.root, true)
            .unwrap()
            .dry
            .remove("trk_a")
            .unwrap();
        for start in [8500, 0, 733, 9500, 1, n - 40, n, n + 1] {
            let mut buf = [[1.; 2]; 733];
            let count = reader.read(start, &mut buf).unwrap();
            assert_eq!(count, n.saturating_sub(start).min(buf.len()));
            if count > 0 {
                assert_eq!(buf[..count], dry[n / 2 + start..n / 2 + start + count]);
            }
            assert!(buf[count..].iter().all(|x| *x == [0.; 2]));
        }
    }
}

#[test]
fn pins_sends_and_printed_native_inserts_are_aligned() {
    let mut pcm = vec![[0.; 2]; 600];
    pcm[70] = [0.125, 0.0625];
    let fixture = Fixture::new("pins", pcm);
    for (pair, before) in [(1, false), (31, false), (31, true)] {
        let mut p = fixture.project.clone();
        p.tracks.insert(
            "trk_src".into(),
            Track {
                channels: 64,
                chain: vec!["dev_copy".into(), "dev_wait".into()],
                ..Default::default()
            },
        );
        p.tracks.insert(
            "trk_bus".into(),
            Track {
                channels: 64,
                chain: vec!["dev_back".into()],
                ..Default::default()
            },
        );
        p.clips.insert(
            "clp_a".into(),
            Clip {
                track: "trk_src".into(),
                content: "cnt_sound".into(),
                length: PPQ / 20,
                ..Default::default()
            },
        );
        p.devices.insert(
            "dev_copy".into(),
            Device {
                kind: "utility".into(),
                pins: Some(Pins {
                    input: 0,
                    output: pair,
                    mid_side: true,
                }),
                ..Default::default()
            },
        );
        p.devices.insert(
            "dev_wait".into(),
            Device {
                kind: "compressor".into(),
                params: Map::from([("lookahead_ms".into(), 3.125), ("ratio".into(), 1.)]),
                ..Default::default()
            },
        );
        p.devices.insert(
            "dev_back".into(),
            Device {
                kind: "utility".into(),
                pins: Some(Pins {
                    input: pair,
                    output: 0,
                    mid_side: false,
                }),
                ..Default::default()
            },
        );
        p.sends.insert(
            "snd_bus".into(),
            Send {
                from: "trk_src".into(),
                to: "trk_bus".into(),
                source_pair: if before { 0 } else { pair },
                target_pair: pair,
                before_fx: before,
                ..Default::default()
            },
        );
        let expected = render(&p, &fixture.root, false).unwrap().master;
        for (i, x) in expected.iter().enumerate() {
            assert_eq!(*x, if i == 70 { [0.25, 0.125] } else { [0.; 2] })
        }
        let ids = std::collections::BTreeSet::from(["dev_wait".into()]);
        let printed = Graph::print(&p, &fixture.root, &ids, |_, _| unreachable!()).unwrap();
        let bytes: Vec<u8> = printed["dev_wait"]
            .iter()
            .flatten()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        let hash = blake3::hash(&bytes).to_hex().to_string();
        fs::write(fixture.root.join(format!("assets/{hash}.freeze")), bytes).unwrap();
        let key = p.freeze_key();
        p.devices.get_mut("dev_wait").unwrap().frozen = Some(Freeze { key, pcm: hash });
        assert_eq!(render(&p, &fixture.root, false).unwrap().master, expected);
        p.sends.get_mut("snd_bus").unwrap().target_pair = 32;
        assert!(p.validate().is_err());
    }
}

fn review_plugin(instrument: bool) -> Device {
    Device {
        kind: "plugin".into(),
        plugin: Some(PluginRef {
            instrument,
            format: "clap".into(),
            id: "review".into(),
            name: "Review".into(),
            binary: "a".repeat(64),
            ..Default::default()
        }),
        ..Default::default()
    }
}
#[test]
fn review_freeze_only_opens_plugins_feeding_the_requested_tap() {
    let f = Fixture::new("tap", vec![[0.125; 2]; 600]);
    let mut p = f.project.clone();
    p.tracks.insert(
        "trk_src".into(),
        Track {
            chain: vec!["dev_missing".into()],
            ..Default::default()
        },
    );
    p.tracks.insert(
        "trk_bus".into(),
        Track {
            chain: vec!["dev_tap".into(), "dev_after".into()],
            ..Default::default()
        },
    );
    p.clips.insert(
        "clp_a".into(),
        Clip {
            track: "trk_src".into(),
            content: "cnt_sound".into(),
            length: PPQ / 20,
            ..Default::default()
        },
    );
    p.devices.insert("dev_missing".into(), review_plugin(false));
    p.devices.insert("dev_after".into(), review_plugin(false));
    p.devices.insert(
        "dev_tap".into(),
        Device {
            kind: "utility".into(),
            ..Default::default()
        },
    );
    p.sends.insert(
        "snd_bus".into(),
        Send {
            from: "trk_src".into(),
            to: "trk_bus".into(),
            before_fx: true,
            ..Default::default()
        },
    );
    let print = |p: &Project| {
        Graph::print(
            p,
            &f.root,
            &std::collections::BTreeSet::from(["dev_tap".into()]),
            |id, _| Err(Error::new("E_VERIFY", id, "missing")),
        )
    };
    assert_eq!(print(&p).unwrap()["dev_tap"][30], [0.125; 2]);
    p.tracks.get_mut("trk_src").unwrap().mute = true;
    assert!(print(&p).unwrap()["dev_tap"].iter().all(|x| *x == [0.; 2]));
    p.tracks.get_mut("trk_src").unwrap().mute = false;
    p.sends.get_mut("snd_bus").unwrap().before_fx = false;
    assert!(print(&p).is_err());
    p.devices.insert(
        "dev_first".into(),
        Device {
            kind: "utility".into(),
            ..Default::default()
        },
    );
    p.tracks
        .get_mut("trk_bus")
        .unwrap()
        .chain
        .insert(0, "dev_first".into());
    let bytes = vec![
        0;
        p.tempo_map()
            .unwrap()
            .frame_at(alujo_time::Tick(p.end_tick()))
            .0 as usize
            * 8
    ];
    let pcm = blake3::hash(&bytes).to_hex().to_string();
    fs::write(f.root.join(format!("assets/{pcm}.freeze")), bytes).unwrap();
    let key = p.freeze_key();
    p.devices.get_mut("dev_first").unwrap().frozen = Some(Freeze { key, pcm });
    assert!(print(&p).is_ok());
    let detector = p.devices.get_mut("dev_tap").unwrap();
    detector.kind = "compressor".into();
    detector.sidechain = Some("trk_src".into());
    let key = p.freeze_key();
    p.devices
        .get_mut("dev_first")
        .unwrap()
        .frozen
        .as_mut()
        .unwrap()
        .key = key;
    let err = print(&p).unwrap_err();
    assert_eq!(err.path, "dev_missing");
}
#[test]
fn review_hosted_notes_ignore_bypassed_native_voice() {
    struct Voice(bool);
    impl ExternalInsert for Voice {
        fn notes(&mut self, notes: &[PluginNote]) {
            self.0 = !notes.is_empty()
        }
        fn process(&mut self, _: i64, frames: &mut [Stereo]) -> bool {
            if self.0 {
                frames.fill([0.125; 2]);
            }
            true
        }
    }
    let mut p = Project::default();
    p.tracks.insert(
        "trk_src".into(),
        Track {
            chain: vec!["dev_host".into(), "dev_native".into()],
            ..Default::default()
        },
    );
    p.devices.insert("dev_host".into(), review_plugin(true));
    p.devices.insert(
        "dev_native".into(),
        Device {
            bypass: true,
            ..Default::default()
        },
    );
    p.contents.insert(
        "cnt_notes".into(),
        Content {
            notes: Map::from([(
                "not_a".into(),
                Note {
                    length: PPQ / 2,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        },
    );
    p.clips.insert(
        "clp_a".into(),
        Clip {
            track: "trk_src".into(),
            content: "cnt_notes".into(),
            length: PPQ,
            ..Default::default()
        },
    );
    let mut live = Live::hosted(&p, std::path::Path::new("."), [0, PPQ], None, |_, _| {
        Some(Box::new(Voice(false)))
    })
    .unwrap();
    let mut data = [[0.; 2]; 128];
    assert_eq!(live.pull(&mut data), 128);
    assert_eq!(data[0], [0.125; 2]);
    let mut bypass = p.clone();
    bypass.devices.get_mut("dev_host").unwrap().bypass = true;
    bypass.tracks.get_mut("trk_src").unwrap().chain.pop();
    bypass.devices.remove("dev_native");
    assert!(
        render(&bypass, std::path::Path::new("."), false)
            .unwrap()
            .master
            .iter()
            .all(|s| *s == [0.; 2])
    );
    bypass
        .devices
        .insert("dev_native".into(), Device::default());
    bypass
        .tracks
        .get_mut("trk_src")
        .unwrap()
        .chain
        .push("dev_native".into());
    assert!(
        render(&bypass, std::path::Path::new("."), false)
            .unwrap()
            .master
            .iter()
            .any(|s| *s != [0.; 2])
    );
    // Source devices are compiled separately. They cannot serve as a
    // frozen insert boundary that silently skips an earlier effect.
    p.devices.get_mut("dev_native").unwrap().frozen = Some(Freeze {
        key: "a".repeat(64),
        pcm: "b".repeat(64),
    });
    assert!(p.validate().is_err());
}
