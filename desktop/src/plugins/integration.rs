//! Opt-in fixture checks. Each invocation needs an empty private settings path.
use super::*;
use alujo_studio::{export, store::Store};
use serde_json::json;

pub(super) fn sandbox() -> (PathBuf, PathBuf) {
    let dir = PathBuf::from(std::env::var_os("ALUJO_HOME").unwrap());
    assert!(!dir.exists());
    fs::create_dir_all(&dir).unwrap();
    let trusted = PathBuf::from(std::env::var_os("ALUJO_FIXTURES").unwrap());
    (dir, trusted)
}

#[test]
#[ignore = "requires disposable editor.clap and editor.vst3 fixtures"]
fn editor_resize_and_crash_recall() {
    let (dir, trusted) = sandbox();
    let mut db = Catalog::new();
    for format in ["clap", "vst3"] {
        let root = dir.join(format);
        let entry = scan(&trusted.join(format!("editor.{format}")), &mut db, false).unwrap();
        let info = &entry.effects[0];
        let id = info.params[0].id.to_string();
        let mut s = Store::create(&root, Project::default()).unwrap();
        let d = edit_plugin(&root, 48000, repeat::device(&entry, info), true).unwrap();
        assert_eq!(d.params[&id], 0.375);
        let digest = d.plugin.as_ref().unwrap().state.clone().unwrap();
        s.apply(
            json!([{"op":"device.insert","track":"master","id":"dev_gain","value":d}]),
            false,
        )
        .unwrap();
        let committed = s.project.hash();
        let mut candidate = d.clone();
        candidate.params.insert(id, 0.5);
        assert!(edit_plugin(&root, 48000, candidate, true).is_err());
        assert_eq!(
            fs::read(dir.join(format!("crashed-{format}"))).unwrap(),
            b"resize"
        );
        drop(s);
        let s = Store::open(&root, true).unwrap();
        assert_eq!(s.project.hash(), committed);
        let (mut h, _, _) = open(
            &db,
            &root,
            48000,
            &s.project.devices["dev_gain"],
            N,
            Mode::Direct,
        )
        .unwrap();
        assert_eq!(h.save().unwrap(), state(&root, &digest).unwrap());
        let mut out = [0.; 2 * N];
        assert_eq!(
            h.process(&[1.; 2 * N], &[], &mut out, Instant::now() + TIMEOUT)
                .unwrap(),
            Status::Processed
        );
        assert_eq!(out, [0.375; 2 * N]);
        h.close().unwrap();
        println!(
            "{format} editor resized, saved, crashed during next resize and recovered {digest}"
        );
    }
}

#[test]
#[ignore = "requires isolated settings and the four stable Windows examples"]
fn stable_project_state() {
    let (dir, trusted) = sandbox();
    let mut db = Catalog::new();
    for file in ["gain.clap", "polysynth.clap", "gain.vst3", "stable.vst3"] {
        let root = dir.join(file);
        let entry = scan(&trusted.join(file), &mut db, false).unwrap();
        let info = &entry.effects[0];
        let mut d = repeat::device(&entry, info);
        let p = &info.params[0];
        d.params
            .insert(p.id.to_string(), p.min + 0.25 * (p.max - p.min));
        let mut s = Store::create(&root, Project::default()).unwrap();
        let d = checkpoint(&root, 48000, d).unwrap();
        let track = if info.instrument {
            "trk_test"
        } else {
            "master"
        };
        s.apply(
            json!([
                {"op":"track.create","id":"trk_test"},
                {"op":"device.insert","track":track,"id":"dev_test","value":d}
            ]),
            false,
        )
        .unwrap();
        let hash = s.project.hash();
        drop(s);
        let s = Store::open(&root, true).unwrap();
        s.check_assets().unwrap();
        assert_eq!(s.project.hash(), hash);
        let reopened = &s.project.devices["dev_test"];
        assert_eq!(reopened.params, d.params);
        let (mut h, events, supported) =
            open(&db, &root, 48000, reopened, N, Mode::Direct).unwrap();
        let key = reopened.plugin.as_ref().unwrap().state.as_ref();
        assert_eq!(supported, key.is_some());
        if let Some(key) = key {
            assert_eq!(h.save().unwrap(), state(&root, key).unwrap());
        } else {
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].value, 0.25);
        }
        h.close().unwrap();
        let fresh = checkpoint(&root, 48000, reopened.clone()).unwrap();
        assert_eq!(fresh.plugin.as_ref().unwrap().state.as_ref(), key);
        println!("{file} project={hash} state={key:?}");
    }
}
#[test]
#[ignore = "requires the pinned Windows fixture set and fresh ALUJO_HOME"]
fn stress_scanner() {
    let (dir, trusted) = sandbox();
    let mut db = Catalog::new();
    for i in 0..500 {
        let crash = i % 20 == 0;
        let path = dir.join(format!("test-{i}.vst3"));
        fs::hard_link(
            trusted.join(if crash { "crash.vst3" } else { "gain.vst3" }),
            &path,
        )
        .unwrap();
        let entry = scan(&path, &mut db, false).unwrap();
        assert_eq!(entry.blocked.is_some(), crash);
        assert_eq!(entry.effects.len(), usize::from(!crash));
        std::thread::sleep(Duration::from_millis(30));
    }
    let loaded = catalog().unwrap();
    assert_eq!(loaded.len(), 500);
    assert_eq!(loaded.values().filter(|e| e.blocked.is_some()).count(), 25);
}
#[test]
#[ignore = "requires the pinned Windows fixture set and fresh ALUJO_HOME"]
fn portable_instrument() {
    let (dir, trusted) = sandbox();
    let mut db = Catalog::new();
    let root = dir.join("source");
    let mut s = Store::create(&root, Project::default()).unwrap();
    let mut devices = vec![];
    for name in ["polysynth.clap", "varies.vst3"] {
        let file = dir.join(name);
        fs::copy(trusted.join(name), &file).unwrap();
        let e = scan(&file, &mut db, false).unwrap();
        devices.push(repeat::device(&e, &e.effects[0]));
    }
    // A second application started scanning with an empty, stale catalog.
    let mut stale = Catalog::new();
    let blocked = scan(&trusted.join("crash.vst3"), &mut stale, false).unwrap();
    assert!(blocked.blocked.is_some());
    assert_eq!(catalog().unwrap().len(), 3);
    let gain = db.values().find(|e| e.format == "vst3").unwrap().effects[0].params[0]
        .id
        .to_string();
    s.apply(json!([
        {"op":"track.create","id":"trk_test"},
        {"op":"device.insert","track":"trk_test","id":"dev_voice","value":devices[0]},
        {"op":"device.insert","track":"master","id":"dev_gain","value":devices[1]},
        {"op":"content.create","id":"cnt_test"},
        {"op":"notes.add","id":"cnt_test","notes":[
            {"key":60,"at":96,"length":76800},{"key":60,"at":276480,"length":15360}
        ]},
        {"op":"clip.create","id":"clp_test","value":{"track":"trk_test","content":"cnt_test","length":307200}},
        {"op":"param.automate","id":"lan_gain","value":{"target":"dev_gain","param":gain,"points":[{"at":0,"value":0.25},{"at":61440,"value":0.9}]}}
    ]),false).unwrap();
    let mut multi = s.project.clone();
    multi.tracks.get_mut("trk_test").unwrap().channels = 4;
    let second = Device {
        pins: Some(Pins {
            input: 0,
            output: 1,
            mid_side: false,
        }),
        ..devices[1].clone()
    };
    multi.devices.insert("dev_pair".into(), second);
    multi
        .tracks
        .get_mut("trk_test")
        .unwrap()
        .chain
        .push("dev_pair".into());
    let multi = freeze_all(&root, &multi).unwrap();
    assert_eq!(
        multi
            .devices
            .values()
            .filter(|d| d.frozen.is_some())
            .count(),
        3
    );
    let reference = engine::render(&multi, &root, false).unwrap().master;
    let printed = freeze_all(&root, &s.project).unwrap();
    let mut thaw = unfreeze_ops(&printed, "dev_voice");
    assert_eq!(thaw.len(), 2, "The master still contains the old synth");
    let thawed = alujo_studio::ops::edit(&printed, &mut thaw, 1).unwrap();
    assert!(thawed.devices.values().all(|d| d.frozen.is_none()));
    let reprinted = freeze(
        &root,
        &printed,
        &std::collections::BTreeSet::from(["dev_voice".into()]),
    )
    .unwrap();
    assert!(reprinted.devices["dev_gain"].frozen.is_none());
    assert!(reprinted.devices["dev_voice"].frozen.is_some());
    let expected = engine::render(&printed, &root, false).unwrap().master;
    assert_eq!(expected.len(), 480000);
    assert!(expected[..100].iter().flatten().all(|&v| v == 0.));
    for start in [0, 432000] {
        assert!(
            expected[start..start + 24000]
                .iter()
                .flatten()
                .any(|v| v.abs() > 0.00001)
        );
    }
    s.apply(json!(freeze_ops(&s.project, &printed)), false)
        .unwrap();
    export::export(
        &s,
        &export::Settings {
            verified: true,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    drop(s);
    for name in ["polysynth.clap", "varies.vst3"] {
        fs::rename(dir.join(name), dir.join(format!("{name}.offline"))).unwrap()
    }
    assert_eq!(
        engine::render(&multi, &root, false).unwrap().master,
        reference
    );
    let copy = dir.join("relocated");
    fs::rename(root, &copy).unwrap();
    export::verify(&copy.join("receipt.json")).unwrap();
    let s = Store::open(&copy, true).unwrap();
    assert_eq!(
        engine::render(&s.project, &copy, false).unwrap().master,
        expected
    );
}
