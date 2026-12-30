use alujo_studio::{model::*, ops, store::Store};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

struct Scratch(PathBuf);
impl Scratch {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!("alujo-fast-{label}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn snapshot_revision(&self) -> u64 {
        let b = fs::read(self.0.join("project.json")).unwrap();
        serde_json::from_slice::<Value>(&b).unwrap()["revision"]
            .as_u64()
            .unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn song() -> Project {
    let mut p = Project::default();
    p.comments.insert("ignored".into(), "contents".into());
    p.origins.insert(
        "nested".into(),
        json!({"contents":null,"x":[1.0,-0.0,1.75]}),
    );
    p.tracks.insert("trk_test".into(), Track::default());
    p.clips.insert(
        "clp_test".into(),
        Clip {
            track: "trk_test".into(),
            content: "cnt_test".into(),
            ..Clip::default()
        },
    );
    let mut c = Content::default();
    c.notes.insert(
        "not_one".into(),
        Note {
            detune_cents: -0.,
            ..Note::default()
        },
    );
    c.cc.insert("1".into(), vec![Point { at: 0, value: 0.3 }]);
    p.contents.insert("cnt_test".into(), c);
    p
}
fn gain(db: f64) -> Value {
    json!([{"op":"track.update","id":"trk_test","value":{"gain_db":db}}])
}

#[test]
fn fast_edits_match_reference_dispatch_diff_and_hash() {
    let dir = Scratch::new("hash");
    let mut reference = song();
    let mut store = Store::create(&dir.0, reference.clone()).unwrap();
    assert_eq!(store.entries[0].hash, reference.hash());
    for batch in [
        gain(-1.5),
        json!([{"op":"clip.move","id":"clp_test","value":{"at":99999}}]),
        json!([{"op":"notes.update","id":"cnt_test","note":"not_one","value":{"detune_cents":0.03125}}]),
        json!([{"op":"clip.resize","id":"clp_test","value":{"length":12345}},
            {"op":"track.update","id":"trk_test","value":{"gain_db":-0.0,"pan":0.3}}]),
        json!([{"op":"clip.move","id":"clp_test","value":{"at":1}}]),
    ] {
        let rev = store.revision();
        let mut ops = batch.as_array().unwrap().clone();
        let expected = ops::edit(&reference, &mut ops, rev + 1).unwrap();
        let preview = store.apply(batch.clone(), true).unwrap();
        assert_eq!(store.revision(), rev);
        assert_eq!(*store.project, reference);
        assert_eq!(preview["project_hash"], expected.hash());
        let reply = store.apply(batch, false).unwrap();
        assert_eq!(reply["project_hash"], expected.hash());
        assert_eq!(
            reply["diff"],
            json!(ops::diff(&json!(reference), &json!(expected)))
        );
        assert_eq!(*store.project, expected);
        reference = expected;
    }
    let invalid = json!([{"op":"track.update","id":"trk_test","value":{"gain_db":-5}},
        {"op":"clip.move","id":"clp_test","value":{"at":-1}}]);
    assert!(store.apply(invalid, false).is_err());
    assert_eq!(*store.project, reference);
    store.apply(json!([{"op":"history.undo"}]), false).unwrap();
    assert_eq!(store.project.clips["clp_test"].at, 99999);
    store.apply(json!([{"op":"history.redo"}]), false).unwrap();
    assert_eq!(store.entries.last().unwrap().hash, reference.hash());
    assert_eq!(dir.snapshot_revision(), 0);
    drop(store);
    assert_eq!(dir.snapshot_revision(), 7);
    let replay = Store::open(&dir.0, true).unwrap();
    assert_eq!(*replay.project, reference);
}

#[test]
fn lock_handoff_recovers_uncheckpointed_tail_and_sees_external_edits() {
    let dir = Scratch::new("lock");
    let mut session = Store::create(&dir.0, song()).unwrap();
    session.apply(gain(-1.), false).unwrap();
    session.suspend().unwrap();
    assert!(session.apply(gain(-2.), false).is_err());
    session.resume().unwrap();
    assert_eq!(dir.snapshot_revision(), 0);
    session.suspend().unwrap();
    let mut other = Store::open(&dir.0, false).unwrap();
    assert_eq!(other.project.tracks["trk_test"].gain_db, -1.);
    assert_eq!(session.resume().unwrap_err().code, "E_BUSY");
    other.apply(gain(-3.), false).unwrap();
    drop(other);
    session.resume().unwrap();
    assert_eq!(session.revision(), 2);
    assert_eq!(session.project.tracks["trk_test"].gain_db, -3.);
    session.apply(gain(-4.), false).unwrap();
    session.suspend().unwrap();
    drop(session);
    assert_eq!(dir.snapshot_revision(), 3);
    let replay = Store::open(&dir.0, true).unwrap();
    assert_eq!(replay.project.tracks["trk_test"].gain_db, -4.);
}

#[test]
fn suspended_destructor_never_replaces_newer_snapshot() {
    let dir = Scratch::new("snapshot");
    let mut stale = Store::create(&dir.0, song()).unwrap();
    stale.apply(gain(-1.), false).unwrap();
    stale.suspend().unwrap();
    let mut active = Store::open(&dir.0, false).unwrap();
    active.apply(gain(-2.), false).unwrap();
    active.checkpoint().unwrap();
    drop(active);
    drop(stale);
    assert_eq!(dir.snapshot_revision(), 2);
    assert_eq!(
        Store::open(&dir.0, false).unwrap().project.tracks["trk_test"].gain_db,
        -2.
    );
}
