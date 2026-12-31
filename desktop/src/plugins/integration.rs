//! Opt-in fixture checks. Each invocation needs an empty private settings path.
use super::*;
use alujo_studio::{export, store::Store};
use serde_json::json;

fn sandbox() -> (PathBuf, PathBuf) {
    let dir = PathBuf::from(std::env::var_os("ALUJO_HOME").unwrap());
    assert!(!dir.exists());
    fs::create_dir_all(&dir).unwrap();
    let trusted = PathBuf::from(std::env::var_os("ALUJO_FIXTURES").unwrap());
    (dir, trusted)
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
    let gain = db.values().find(|e| e.format == "vst3").unwrap().effects[0].params[0]
        .id
        .to_string();
    s.apply(json!([
        {"op":"track.create","id":"trk_test"},
        {"op":"device.insert","track":"trk_test","id":"dev_voice","value":devices[0]},
        {"op":"device.insert","track":"master","id":"dev_gain","value":devices[1]},
        {"op":"content.create","id":"cnt_test"},
        {"op":"notes.add","id":"cnt_test","notes":[{"key":60,"at":96,"length":480}]},
        {"op":"clip.create","id":"clp_test","value":{"track":"trk_test","content":"cnt_test","length":1920}},
        {"op":"param.automate","id":"lan_gain","value":{"target":"dev_gain","param":gain,"points":[{"at":0,"value":0.25},{"at":960,"value":0.9}]}}
    ]),false).unwrap();
    let printed = freeze_all(&root, &s.project).unwrap();
    let expected = engine::render(&printed, &root, false).unwrap().master;
    assert!(expected[..100].iter().flatten().all(|&v| v == 0.));
    assert!(expected.iter().flatten().any(|v| v.abs() > 0.00001));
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
    let copy = dir.join("relocated");
    fs::rename(root, &copy).unwrap();
    export::verify(&copy.join("receipt.json")).unwrap();
    let s = Store::open(&copy, true).unwrap();
    assert_eq!(
        engine::render(&s.project, &copy, false).unwrap().master,
        expected
    );
}
