//! Regression tests for export isolation, audio routing and source disclosure.
use alujo_dsp::math::wide::max;
use alujo_studio::{
    audio,
    export::{self, Settings},
    formats,
    model::*,
    store::Store,
};
use serde_json::json;
use std::{fs, path::Path};

fn fixture(root: &Path) -> Project {
    fs::create_dir(root.join("assets")).unwrap();
    let mut p = Project {
        length: 3840,
        ..Default::default()
    };
    for (k, pair) in [("a", [0.125, 0.]), ("b", [0., 0.5])] {
        let hash = formats::stage_pcm(root, &mut p, k.into(), &vec![pair; 6000]).unwrap();
        p.tracks.insert(
            format!("trk_{k}"),
            Track {
                kind: "audio".into(),
                ..Default::default()
            },
        );
        p.contents.insert(
            format!("cnt_{k}"),
            Content {
                asset: Some(hash),
                ..Default::default()
            },
        );
        p.clips.insert(
            format!("clp_{k}"),
            Clip {
                track: format!("trk_{k}"),
                content: format!("cnt_{k}"),
                length: 3840,
                ..Default::default()
            },
        );
    }
    p.validate().unwrap();
    p
}
fn peak(x: &[[f32; 2]]) -> f64 {
    x.iter()
        .flatten()
        .map(|&v| max(v.into(), (-v).into()))
        .fold(0., max)
}
fn only(track: &str) -> Settings {
    Settings {
        tracks: vec![track.into()],
        ..Default::default()
    }
}

#[test]
fn mix_export_audit() {
    let root = std::env::temp_dir().join(format!("alujo-mix-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let p = fixture(&root);
    let render = |p: &Project, opt: &Settings| export::render_selection(&root, p, opt).unwrap();
    let full = Settings {
        stems: true,
        dry: true,
        ..Default::default()
    };
    let raw = render(&p, &full);
    assert_eq!(raw.master.len(), 6000);
    assert_eq!(raw.master[500], [0.125, 0.5]);
    assert_eq!(render(&p, &only("trk_a")).master, raw.stems["trk_a"]);
    let mut data = json!({});
    let dest = root.join("store");
    let stage = |dir: &Path, project: &Project| {
        let store = Store::create(dir, project.clone()).unwrap();
        for key in project.assets.keys() {
            let file = format!("assets/{key}.wav");
            fs::copy(root.join(&file), dir.join(&file)).unwrap();
        }
        store
    };
    let store = stage(&dest, &p);
    // A previous, intentionally complete export must stay untouched.
    export::export(
        &store,
        &Settings {
            bits: 32,
            ..full.clone()
        },
        None,
    )
    .unwrap();
    let old = dest.join("exports/dry_trk_b.wav");
    let prior = fs::read(&old).unwrap();
    let focused = Settings {
        bits: 32,
        verified: true,
        dry: true,
        stems: true,
        ..only("trk_a")
    };
    let info = export::export(&store, &focused, None).unwrap();
    assert_eq!(export::export(&store, &focused, None).unwrap(), info);
    drop(store);
    let receipt = export::verify(&dest.join("receipt.json")).unwrap();
    let master = dest.join(info["file"].as_str().unwrap());
    let delivery = master.parent().unwrap();
    assert_ne!(delivery, dest.join("exports"));
    assert_eq!(fs::read(old).unwrap(), prior);
    assert!(
        fs::read_dir(delivery).unwrap().all(|f| !f
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("trk_b"))
    );
    assert_eq!(receipt["files"], 3);
    let files = info["outputs"].as_array().unwrap();
    assert_eq!(
        files
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["master", "trk_a", "dry_trk_a"]
    );
    for f in files {
        let path = dest.join(f["file"].as_str().unwrap());
        assert_eq!(path.parent(), Some(delivery));
        assert_eq!(audio::read(&path).unwrap().1, raw.stems["trk_a"]);
        assert_eq!(f["provenance"]["original_recordings"], json!(["clp_a"]));
    }
    data["selected"] = json!({"files":receipt["files"],"verified":receipt["verified"],"excluded_files":0,"residual":info["stem_sum_max_error"]});
    // A stray delivery file must block replay and overwrite, not be
    // silently included in the folder or removed.
    let stray = delivery.join("dry_trk_b.wav");
    fs::write(&stray, &prior).unwrap();
    assert_eq!(
        export::verify(&dest.join("receipt.json")).unwrap_err().code,
        "E_VERIFY"
    );
    let reopened = Store::open(&dest, true).unwrap();
    assert_eq!(
        export::export(&reopened, &focused, None).unwrap_err().code,
        "E_IN_USE"
    );
    assert_eq!(fs::read(&stray).unwrap(), prior);
    drop(reopened);
    data["selected"]["stray_file_refused"] = json!(true);
    let mut wet = p.clone();
    wet.tracks.insert(
        "trk_fx".into(),
        Track {
            kind: "return".into(),
            ..Default::default()
        },
    );
    wet.sends.insert(
        "snd_a".into(),
        Send {
            from: "trk_a".into(),
            to: "trk_fx".into(),
            ..Default::default()
        },
    );
    let return_dir = root.join("return");
    let effects = stage(&return_dir, &wet);
    let bus_info = export::export(
        &effects,
        &Settings {
            stems: true,
            verified: true,
            bits: 32,
            ..only("trk_fx")
        },
        None,
    )
    .unwrap();
    assert_eq!(bus_info["stem_sum_max_error"].as_f64(), Some(0.));
    drop(effects);
    assert_eq!(
        export::verify(&return_dir.join("receipt.json")).unwrap()["files"],
        2
    );
    data["return_residual"] = bus_info["stem_sum_max_error"].clone();
    let mut solo = wet.clone();
    solo.tracks.get_mut("trk_fx").unwrap().solo = true;
    let printed = render(
        &wet,
        &Settings {
            through_master: true,
            ..full.clone()
        },
    );
    let wet_only = render(&wet, &only("trk_fx"));
    assert_eq!(wet_only.master, render(&solo, &full).master);
    assert_eq!(wet_only.master, raw.stems["trk_a"]);
    assert_eq!(printed.stems["trk_fx"], wet_only.master);
    // A parallel direct route and a solo-safe sibling sharing the same
    // downstream group must not reappear in a through-master return.
    let mut nested = wet.clone();
    nested.tracks.get_mut("trk_b").unwrap().solo_safe = true;
    for t in nested.tracks.values_mut() {
        t.output = "trk_group".into();
    }
    nested.tracks.insert(
        "trk_group".into(),
        Track {
            kind: "group".into(),
            ..Default::default()
        },
    );
    nested.clips.insert(
        "clp_bus".into(),
        Clip {
            track: "trk_group".into(),
            ..nested.clips["clp_b"].clone()
        },
    );
    for quick in [false, true] {
        let opt = Settings {
            quick,
            range: Some([960, 2880]),
            stems: true,
            dry: true,
            through_master: true,
            ..only("trk_fx")
        };
        let part = render(&nested, &opt);
        assert_eq!(part.master, wet_only.master[1500..4500]);
        assert_eq!(part.stems.len(), 1);
        assert_eq!(part.stems["trk_fx"], part.master);
        assert_eq!(part.dry["trk_fx"], part.master);
        let disclosures = export::Disclosures::new(&nested, &opt).unwrap();
        for name in ["master", "trk_fx", "dry_trk_fx"] {
            assert_eq!(
                disclosures.output(name, "test")["original_recordings"],
                json!(["clp_a"])
            );
        }
    }
    data["return"] = json!({"solo":render(&solo,&full).master[500],"selected":wet_only.master[500],"through_master":printed.stems["trk_fx"][500],"post":render(&wet,&full).stems["trk_fx"][500]});
    wet.devices.insert(
        "dev_gain".into(),
        Device {
            kind: "utility".into(),
            params: Map::from([("gain_db".into(), -6.)]),
            ..Default::default()
        },
    );
    wet.tracks
        .get_mut("trk_a")
        .unwrap()
        .chain
        .push("dev_gain".into());
    for (pre, before_fx) in [(false, false), (true, false), (true, true)] {
        let send = wet.sends.get_mut("snd_a").unwrap();
        send.pre = pre;
        send.before_fx = before_fx;
        let t = wet.tracks.get_mut("trk_a").unwrap();
        t.gain_db = -6.;
        t.mute = false;
        let mix = render(&wet, &full);
        let tap = if before_fx {
            "pre_fx"
        } else if pre {
            "pre_fader"
        } else {
            "post_fader"
        };
        // Unity, -6 dB and -12 dB relative to the known input.
        let expected = if before_fx {
            0.125
        } else if pre {
            0.0626484
        } else {
            0.03139858
        };
        let sample = mix.stems["trk_fx"][500][0];
        assert!((-1e-6..1e-6).contains(&(sample - expected)));
        data["send"][tap] = json!(sample);
        wet.tracks.get_mut("trk_a").unwrap().mute = true;
        assert_eq!(render(&wet, &full).master, raw.stems["trk_b"]);
    }
    let mut bus = p.clone();
    bus.tracks.insert(
        "trk_bus".into(),
        Track {
            kind: "group".into(),
            ..Default::default()
        },
    );
    for k in ["trk_a", "trk_b"] {
        bus.tracks.get_mut(k).unwrap().output = "trk_bus".into();
    }
    assert_eq!(render(&bus, &only("trk_a")).master, raw.stems["trk_a"]);
    assert_eq!(render(&bus, &only("trk_bus")).master, raw.master);
    bus.lanes.insert(
        "lan_a".into(),
        Lane {
            target: "trk_a".into(),
            param: "gain_db".into(),
            points: vec![
                Point { at: 0, value: 0. },
                Point {
                    at: 3840,
                    value: -12.,
                },
            ],
        },
    );
    let automated = render(&bus, &full);
    assert!((-1e-5..1e-5).contains(&(automated.master[3000][0] - 0.0626484)));
    let part = render(
        &bus,
        &Settings {
            range: Some([960, 2880]),
            ..full.clone()
        },
    );
    assert_eq!(part.master, automated.master[1500..4500]);
    for k in bus.tracks.keys() {
        assert_eq!(part.stems[k], automated.stems[k][1500..4500]);
        assert_eq!(part.dry[k], automated.dry[k][1500..4500]);
    }
    let mut duck = p.clone();
    duck.tracks
        .get_mut("trk_a")
        .unwrap()
        .chain
        .push("dev_fx".into());
    duck.devices.insert(
        "dev_fx".into(),
        Device {
            kind: "compressor".into(),
            sidechain: Some("trk_b".into()),
            params: Map::from([("threshold_db".into(), -24.), ("attack_ms".into(), 1.)]),
            ..Default::default()
        },
    );
    let whole = render(&duck, &full);
    let selected = render(&duck, &only("trk_a"));
    let mastered = render(
        &duck,
        &Settings {
            through_master: true,
            ..full.clone()
        },
    );
    let focused = Settings {
        through_master: true,
        ..only("trk_a")
    };
    let disclosures = export::Disclosures::new(&duck, &focused).unwrap();
    assert_eq!(
        disclosures.output("master", "test")["original_recordings"],
        json!(["clp_a", "clp_b"])
    );
    assert_eq!(
        disclosures.output("dry_trk_a", "test")["original_recordings"],
        json!(["clp_a"])
    );
    duck.tracks.get_mut("trk_a").unwrap().solo = true;
    let heard = render(&duck, &full);
    assert_eq!(heard.master, whole.stems["trk_a"]);
    assert_ne!(heard.master, raw.stems["trk_a"]);
    assert_eq!(heard.master, selected.master);
    assert_eq!(heard.master, mastered.stems["trk_a"]);
    data["sidechain"] = json!({"solo":heard.master[5000],"selected":selected.master[5000],"post":whole.stems["trk_a"][5000],"through_master":mastered.stems["trk_a"][5000]});
    let mut tail = p.clone();
    tail.clips.remove("clp_b");
    tail.clips.get_mut("clp_a").unwrap().length = 960;
    tail.tracks
        .get_mut("trk_a")
        .unwrap()
        .chain
        .push("dev_fx".into());
    tail.devices.insert(
        "dev_fx".into(),
        Device {
            kind: "delay".into(),
            params: Map::from([("delay_ms".into(), 40.)]),
            ..Default::default()
        },
    );
    let opt = Settings {
        range: Some([960, 3840]),
        ..Default::default()
    };
    let range = render(&tail, &opt);
    assert_eq!(range.master, render(&tail, &full).master[1500..]);
    assert!(peak(&range.master) > 0.);
    let dir = root.join("tail");
    let history = export::Disclosures::new(&tail, &opt).unwrap();
    assert_eq!(
        history.output("dry_trk_a", "test")["original_recordings"],
        json!([])
    );
    let tail_store = stage(&dir, &tail);
    let published = export::export(
        &tail_store,
        &Settings {
            bits: 32,
            verified: true,
            ..opt
        },
        None,
    )
    .unwrap();
    drop(tail_store);
    let checked = export::verify(&dir.join("receipt.json")).unwrap();
    assert_eq!(
        audio::read(&dir.join("exports/master.wav")).unwrap().1,
        range.master
    );
    assert_eq!(
        published["provenance"]["original_recordings"],
        json!(["clp_a"])
    );
    assert_eq!(checked["verified"], true);
    // History must also propagate from a downstream master effect.
    tail.tracks.get_mut("trk_a").unwrap().chain.clear();
    tail.master.push("dev_fx".into());
    let late = Settings {
        range: Some([960, 3840]),
        through_master: true,
        stems: true,
        ..only("trk_a")
    };
    let master_fx = render(&tail, &late);
    assert_eq!(master_fx.stems["trk_a"], range.master);
    let history = export::Disclosures::new(&tail, &late).unwrap();
    assert_eq!(
        history.output("trk_a", "test")["original_recordings"],
        json!(["clp_a"])
    );
    assert_eq!(
        history.output("dry_trk_a", "test")["original_recordings"],
        json!([])
    );
    data["tail"] = json!({"peak":peak(&range.master),"originals":published["provenance"]["original_recordings"],"frames":range.master.len(),"verified":checked["verified"]});
    // A sampler can release after clip end even before the first insert.
    // Play key 126 transposed to 128, clamped by the renderer to 127.
    let mut sampler = p.clone();
    sampler.clips.remove("clp_b");
    sampler.contents.insert(
        "cnt_keys".into(),
        Content {
            notes: Map::from([(
                "not_hit".into(),
                Note {
                    key: 126,
                    length: 960,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        },
    );
    let c = sampler.clips.get_mut("clp_a").unwrap();
    c.content = "cnt_keys".into();
    c.transpose = 2;
    c.length = 960;
    let track = sampler.tracks.get_mut("trk_a").unwrap();
    track.kind = "instrument".into();
    track.chain.push("dev_voice".into());
    sampler.devices.insert(
        "dev_voice".into(),
        Device {
            kind: "sampler".into(),
            regions: vec![Region {
                asset: p.contents["cnt_a"].asset.clone().unwrap(),
                lo: 127,
                hi: 127,
                root: 127,
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    for id in ["trk_a", "trk_b"] {
        if id == "trk_b" {
            sampler.devices.get_mut("dev_voice").unwrap().regions[0].bus = Some(id.into());
        }
        let opt = Settings {
            range: Some([960, 1920]),
            dry: true,
            ..only(id)
        };
        let voice = render(&sampler, &opt);
        let level = peak(&voice.dry[id]);
        assert!(level > 0.);
        let disclosure = export::Disclosures::new(&sampler, &opt).unwrap();
        assert_eq!(
            disclosure.output(&format!("dry_{id}"), "test")["original_recordings"],
            json!(["clp_a"])
        );
        data["sampler_release"][id] = json!(level);
    }
    let mut freeze = p.clone();
    freeze
        .tracks
        .get_mut("trk_a")
        .unwrap()
        .chain
        .push("dev_fx".into());
    freeze.devices.insert(
        "dev_fx".into(),
        Device {
            kind: "plugin".into(),
            plugin: Some(PluginRef {
                format: "clap".into(),
                id: "probe".into(),
                name: "Probe".into(),
                binary: "a".repeat(64),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let bytes: Vec<_> = raw.stems["trk_a"]
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let pcm = blake3::hash(&bytes).to_hex().to_string();
    fs::write(root.join(format!("assets/{pcm}.freeze")), bytes).unwrap();
    let key = freeze.freeze_key();
    freeze.devices.get_mut("dev_fx").unwrap().frozen = Some(Freeze { key, pcm });
    assert_eq!(render(&freeze, &full).master, raw.master);
    assert_eq!(render(&freeze, &only("trk_a")).master, raw.stems["trk_a"]);
    let through = Settings {
        through_master: true,
        ..full.clone()
    };
    assert_eq!(render(&freeze, &through).stems, raw.stems);
    let check_blocked = |p: &Project| {
        assert_eq!(
            export::render_selection(&root, p, &only("trk_a"))
                .err()
                .unwrap()
                .code,
            "E_IN_USE"
        );
    };
    let mut stale = freeze.clone();
    stale.clips.get_mut("clp_a").unwrap().gain_db = -9.;
    check_blocked(&stale);
    // A valid print of the whole bus cannot be split into its components.
    let mut combined = p.clone();
    combined.tracks.insert(
        "trk_group".into(),
        Track {
            kind: "group".into(),
            chain: vec!["dev_fx".into()],
            ..Default::default()
        },
    );
    for id in ["trk_a", "trk_b"] {
        combined.tracks.get_mut(id).unwrap().output = "trk_group".into();
    }
    combined.devices = freeze.devices.clone();
    let bytes: Vec<_> = raw
        .master
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let pcm = blake3::hash(&bytes).to_hex().to_string();
    fs::write(root.join(format!("assets/{pcm}.freeze")), bytes).unwrap();
    let key = combined.freeze_key();
    combined.devices.get_mut("dev_fx").unwrap().frozen = Some(Freeze { key, pcm });
    assert_eq!(render(&combined, &only("trk_group")).master, raw.master);
    check_blocked(&combined);
    assert!(export::render_selection(&root, &combined, &through).is_err());
    // A muted sibling was already silent in the saved group print.
    combined.tracks.get_mut("trk_b").unwrap().mute = true;
    let key = combined.freeze_key();
    let pcm = freeze.devices["dev_fx"]
        .frozen
        .as_ref()
        .unwrap()
        .pcm
        .clone();
    combined.devices.get_mut("dev_fx").unwrap().frozen = Some(Freeze { key, pcm });
    assert_eq!(render(&combined, &only("trk_a")).master, raw.stems["trk_a"]);
    data["freeze"] = json!({"full_matches":true,"selected_matches":true,"through_master_matches":true,"stale_refused":true,"inseparable_refused":true,"muted_sibling_matches":true});
    fs::remove_dir_all(&root).unwrap();
    println!("MIX_AUDIT {data}");
}
