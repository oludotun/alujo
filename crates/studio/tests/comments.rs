use alujo_studio::{comments::locate, inspect, model::*, ops, store::Store, versions};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

fn fixture() -> Project {
    let mut p = Project::default();
    p.comments
        .insert("legacy".into(), "Previous feedback".into());
    let mut batch = json!([
        {"op":"track.create","id":"trk_keys","value":{"name":"Keys"}},
        {"op":"track.create","id":"trk_b"},
        {"op":"section.create","id":"sec_a","value":{"at":61440,"length":245760}},
        {"op":"content.create","id":"cnt_a","value":{"notes":{"not_a":{"at":36000,"key":60},"not_b":{"at":36000,"key":63}}}},
        {"op":"clip.create","id":"clp_a","value":{"content":"cnt_a","track":"trk_keys"}},
        {"op":"clip.duplicate","id":"clp_a","new_id":"clp_b"}
    ]);
    ops::edit(&p, batch.as_array_mut().unwrap(), 1).unwrap()
}
fn apply(p: &Project, mut batch: Value) -> Project {
    ops::edit(p, batch.as_array_mut().unwrap(), 5).unwrap()
}
fn pins() -> Value {
    json!([
        {"op":"comment.create","id":"cmt_bar","text":"Build","target":{"kind":"bar","bar":3}},
        {"op":"comment.create","id":"cmt_part","text":"Verse","target":{"kind":"bar","bar":2,"section":"sec_a"}},
        {"op":"comment.create","id":"cmt_track","text":"Balance","target":{"kind":"track","track":"trk_keys"}},
        {"op":"comment.create","id":"cmt_note","text":"Shorten","target":{"kind":"note","clip":"clp_a","note":"not_b"}}
    ])
}
fn tick(p: &Project, id: &str) -> i64 {
    locate(p, &p.pins[id]).unwrap().tick.unwrap()
}

#[test]
fn meter_tempo_section_and_global_ripple() {
    let p = apply(&fixture(), pins());
    assert_eq!(tick(&p, "cmt_bar"), 122880);
    assert_eq!(tick(&p, "cmt_part"), 122880);
    let q = apply(
        &p,
        json!([
            {"op":"section.move","id":"sec_a","value":{"at":138240}},
            {"op":"tempo.write","value":[{"at":0,"bpm":90}]},
            {"op":"meter.write","value":[{"at":0,"numerator":3,"denominator":4}]}
        ]),
    );
    assert_eq!(tick(&q, "cmt_bar"), 92160);
    assert_eq!(tick(&q, "cmt_part"), 184320);
    let r = apply(&q, json!([{"op":"comment.ripple","at":0,"delta":46080}]));
    assert_eq!(tick(&r, "cmt_bar"), 138240);
    assert_eq!(tick(&r, "cmt_part"), 184320);
    let r = apply(
        &r,
        json!([{"op":"comment.ripple","at":138240,"delta":-46080}]),
    );
    assert!(r.pins["cmt_bar"].detached);
    assert!(locate(&r, &r.pins["cmt_bar"]).is_none());
}

#[test]
fn split_move_transpose_unlink_trim_and_edit_one_note_of_a_chord() {
    let p = apply(&fixture(), pins());
    let q = apply(
        &p,
        json!([
            {"op":"clip.split","at":36000,"id":"clp_a","new_id":"clp_right"},
            {"op":"clip.move","id":"clp_right","value":{"at":90000,"track":"trk_b","transpose":3}},
            {"op":"track.update","id":"trk_keys","value":{"name":"A new name","order":"c"}},
            {"op":"clip.unlink","id":"clp_right"}
        ]),
    );
    assert_eq!(
        q.pins["cmt_note"].target,
        Anchor::Note {
            clip: "clp_right".into(),
            note: "not_b".into()
        }
    );
    let cnt = &q.clips["clp_right"].content;
    let r = apply(
        &q,
        json!([
            {"op":"notes.delete","id":"cnt_a","note":"not_b"},
            {"op":"notes.update","id":cnt,"note":"not_b","value":{"at":38000,"key":69,"length":1000}}
        ]),
    );
    let note = locate(&r, &r.pins["cmt_note"]).unwrap();
    assert_eq!(note.tick, Some(92000));
    assert_eq!(note.track.as_deref(), Some("trk_b"));
    assert_eq!(note.key, Some(72));
    assert_eq!(
        locate(&r, &r.pins["cmt_track"]).unwrap().track.as_deref(),
        Some("trk_keys")
    );
    let clipped = apply(
        &r,
        json!([{"op":"clip.resize","id":"clp_right","value":{"length":1000}}]),
    );
    assert!(locate(&clipped, &clipped.pins["cmt_note"]).unwrap().outside);
    let extended = apply(
        &clipped,
        json!([{"op":"clip.resize","id":"clp_right","value":{"length":8000}}]),
    );
    assert_eq!(tick(&extended, "cmt_note"), 92000);
}

#[test]
fn detach_on_delete_and_id_reuse_repin_and_resolve() {
    let p = apply(&fixture(), pins());
    let q = apply(
        &p,
        json!([
            {"op":"track.delete","id":"trk_keys","cascade":true},
            {"op":"track.create","id":"trk_keys"},
            {"op":"section.delete","id":"sec_a"}
        ]),
    );
    for id in ["cmt_note", "cmt_track", "cmt_part"] {
        assert!(q.pins[id].detached);
    }
    let r = apply(
        &q,
        json!([
            {"op":"comment.repin","id":"cmt_note","target":{"kind":"track","track":"trk_b"}},
            {"op":"comment.update","id":"cmt_note","text":"Check this again"},
            {"op":"comment.resolve","id":"cmt_note"}
        ]),
    );
    assert_eq!(r.pins["cmt_note"].text, "Check this again");
    assert!(r.pins["cmt_note"].resolved && !r.pins["cmt_note"].detached);
    let r = apply(
        &r,
        json!([{"op":"comment.reopen","id":"cmt_note"},{"op":"comment.delete","id":"cmt_bar"}]),
    );
    assert!(!r.pins["cmt_note"].resolved);
    assert_eq!(r.pins.len(), 3);
    assert_eq!(
        inspect::query(&r, &json!({"select":"comments"})).unwrap()["total"],
        4
    );
    assert_eq!(
        inspect::query(&r, &json!({"select":"pins","where":{"track":"trk_b"}})).unwrap()["total"],
        1
    );
}

#[test]
fn rejects_invalid_anchors_and_ambiguous_input() {
    let p = fixture();
    for target in [
        json!({"kind":"bar","bar":0}),
        json!({"kind":"bar","bar":88,"section":"sec_a"}),
        json!({"kind":"track","track":"trk_missing"}),
        json!({"kind":"note","clip":"clp_a","note":"not_wrong"}),
        json!({"kind":"track","track":"trk_b","bar":1}),
    ] {
        assert!(
            ops::edit(
                &p,
                &mut [json!({"op":"comment.create","target":target,"text":"check"})],
                2
            )
            .is_err()
        );
    }
    for text in ["   ".to_owned(), "x".repeat(4097)] {
        assert!(
            ops::edit(
                &p,
                &mut [json!({"op":"comment.create","text":text,"target":{"kind":"bar","bar":1}})],
                1
            )
            .is_err()
        );
    }
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}

#[test]
fn journal_snapshot_undo_replay_and_audio_identity() {
    let temp = Temp(std::env::temp_dir().join(format!("alujo-feedback-{}", std::process::id())));
    let p = fixture();
    let mut store = Store::create(&temp.0, p.clone()).unwrap();
    store.apply(pins(), false).unwrap();
    assert_eq!(store.project.hash(), p.hash());
    assert_eq!(store.project.freeze_key(), p.freeze_key());
    assert_eq!(inspect::overview(&store)["open_comments"], 4);
    store
        .apply(
            json!([{"op":"clip.move","id":"clp_a","value":{"at":3000}}]),
            false,
        )
        .unwrap();
    assert_eq!(tick(&store.project, "cmt_note"), 39000);
    store
        .apply(
            json!([{"op":"notes.delete","id":"cnt_a","note":"not_b"}]),
            false,
        )
        .unwrap();
    assert!(store.project.pins["cmt_note"].detached);
    store.apply(json!([{"op":"history.undo"}]), false).unwrap();
    assert_eq!(tick(&store.project, "cmt_note"), 39000);
    store.checkpoint().unwrap();
    drop(store);
    let file = temp.0.join("project.json");
    let mut snap: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    snap["project"]["pins"]["cmt_note"]["text"] = json!("altered");
    fs::write(file, serde_json::to_vec(&snap).unwrap()).unwrap();
    let mut s = Store::open(&temp.0, false).unwrap();
    assert_eq!(s.project.pins["cmt_note"].text, "Shorten");
    s.apply(json!([{"op":"history.redo"}]), false).unwrap();
    drop(s);
    assert!(Store::open(&temp.0, true).unwrap().project.pins["cmt_note"].detached);
}

#[test]
fn independent_feedback_merges_and_conflicting_text_needs_review() {
    let p = fixture();
    let a = apply(&p, json!([pins()[0]]));
    let b = apply(&p, json!([pins()[1]]));
    let (combined, r) = versions::three_way(&p, &a, &b, &Value::Null).unwrap();
    assert_eq!(r["unresolved"], 0);
    assert_eq!(combined.pins.len(), 2);
    let change = |v| {
        apply(
            &combined,
            json!([{"op":"comment.update","id":"cmt_bar","text":v}]),
        )
    };
    let (_, report) =
        versions::three_way(&combined, &change("Left"), &change("Right"), &Value::Null).unwrap();
    assert_eq!(report["unresolved"], 1);
}

#[test]
fn merge_keeps_note_identity_atomic_and_detaches_removed_targets() {
    let p = apply(
        &fixture(),
        json!([pins()[0], {"op":"clip.unlink","id":"clp_b"}]),
    );
    let repin = |clip, note| {
        apply(
            &p,
            json!([{"op":"comment.repin","id":"cmt_bar",
        "target":{"kind":"note","clip":clip,"note":note}}]),
        )
    };
    let a = repin("clp_a", "not_a");
    let b = repin("clp_b", "not_b");
    let (_, conflicts) = versions::three_way(&p, &a, &b, &Value::Null).unwrap();
    assert_eq!(conflicts["unresolved"], 1);
    assert_eq!(conflicts["conflicts"][0]["path"], "/pins/cmt_bar/target");
    let (picked, _) =
        versions::three_way(&p, &a, &b, &json!({"/pins/cmt_bar/target":"theirs"})).unwrap();
    assert_eq!(picked.pins, b.pins);
    assert_eq!(tick(&picked, "cmt_bar"), tick(&b, "cmt_bar"));

    let deleted = apply(&p, json!([{"op":"comment.delete","id":"cmt_bar"}]));
    let added = apply(&p, json!([pins()[2]]));
    let (mix, report) = versions::three_way(&p, &deleted, &added, &Value::Null).unwrap();
    assert_eq!(report["unresolved"], 0);
    assert_eq!(mix.pins.len(), 1);
    assert!(mix.pins.contains_key("cmt_track"));
    let removed = apply(
        &p,
        json!([{"op":"track.delete","id":"trk_keys","cascade":true}]),
    );
    let (mix, _) = versions::three_way(&p, &removed, &added, &Value::Null).unwrap();
    assert!(mix.pins["cmt_track"].detached);
}
