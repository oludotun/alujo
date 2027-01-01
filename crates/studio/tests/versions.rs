use alujo_studio::{model::*, store::Store, versions::*};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
fn open(tag: &str) -> (Temp, Store) {
    let root =
        Temp(std::env::temp_dir().join(format!("alujo-versions-{}-{tag}", std::process::id())));
    let s = Store::create(&root.0, project()).unwrap();
    (root, s)
}
fn project() -> Project {
    let mut p = Project::default();
    p.tracks.insert(
        "trk_a".into(),
        Track {
            chain: vec!["dev_a".into()],
            ..Default::default()
        },
    );
    p.tracks.insert(
        "trk_b".into(),
        Track {
            kind: "return".into(),
            ..Default::default()
        },
    );
    p.sends.insert(
        "snd_a".into(),
        Send {
            from: "trk_a".into(),
            to: "trk_b".into(),
            ..Default::default()
        },
    );
    p.devices.insert(
        "dev_a".into(),
        Device {
            params: Map::from([("attack".into(), 0.2)]),
            ..Default::default()
        },
    );
    p.contents.insert(
        "cnt_a".into(),
        Content {
            notes: Map::from([
                ("not_a".into(), Note::default()),
                (
                    "not_b".into(),
                    Note {
                        at: 15360,
                        ..Default::default()
                    },
                ),
            ]),
            ..Default::default()
        },
    );
    p.clips.insert(
        "clp_a".into(),
        Clip {
            track: "trk_a".into(),
            content: "cnt_a".into(),
            ..Default::default()
        },
    );
    p.lanes.insert(
        "lan_a".into(),
        Lane {
            target: "trk_a".into(),
            param: "pan".into(),
            points: (0..6)
                .map(|i| Point {
                    at: i * 100,
                    value: 0.,
                })
                .collect(),
        },
    );
    p.validate().unwrap();
    p
}
fn run(s: &mut Store, mut args: Value) -> Value {
    args["base"] = json!(s.revision());
    command(s, &args).unwrap()
}
fn change(s: &mut Store, v: Value) {
    s.apply(json!([{"op":"track.update","id":"trk_a","value":v}]), false)
        .unwrap();
}
#[test]
fn branch_heads_replay_undo_and_repeat_merge() {
    let (tmp, mut s) = open("heads");
    run(&mut s, json!({"action":"branch.create","name":"Alt"}));
    change(&mut s, json!({"pan":0.4}));
    let stale = s.revision();
    run(&mut s, json!({"action":"branch.switch","name":"Alt"}));
    assert_eq!(s.project.tracks["trk_a"].pan, 0.);
    assert!(
        s.apply(
            json!({"base":stale,"ops":[{"op":"project.set","value":{"seed":5}}]}),
            false
        )
        .is_err()
    );
    change(&mut s, json!({"gain_db":-9.}));
    run(&mut s, json!({"action":"branch.switch","name":"main"}));
    s.apply(json!([{"op":"history.undo"}]), false).unwrap();
    assert_eq!(s.project.tracks["trk_a"].pan, 0.);
    s.apply(json!([{"op":"history.redo"}]), false).unwrap();
    run(&mut s, json!({"action":"branch.merge","name":"Alt"}));
    assert_eq!(s.project.tracks["trk_a"].gain_db, -9.);
    assert_eq!(s.project.tracks["trk_a"].pan, 0.4);
    s.apply(json!([{"op":"history.undo"}]), false).unwrap();
    assert_eq!(s.project.tracks["trk_a"].gain_db, 0.);
    s.apply(json!([{"op":"history.redo"}]), false).unwrap();
    run(&mut s, json!({"action":"branch.switch","name":"Alt"}));
    change(&mut s, json!({"gain_db":-6.}));
    run(&mut s, json!({"action":"branch.switch","name":"main"}));
    run(&mut s, json!({"action":"branch.merge","name":"Alt"}));
    assert_eq!(s.project.tracks["trk_a"].gain_db, -6.);
    let state = list(&s).unwrap();
    drop(s);
    let mut s = Store::open(&tmp.0, true).unwrap();
    assert_eq!(list(&s).unwrap(), state);
    assert!(
        command(
            &mut s,
            &json!({"base":0,"action":"branch.discard","name":"Alt"})
        )
        .is_err()
    );
    let result = run(&mut s, json!({"action":"branch.discard","name":"Alt"}));
    assert!(result["branches"]["Alt"].is_null());
    assert_eq!(s.project_at(4).unwrap().tracks["trk_a"].gain_db, -9.);
}
#[test]
fn conflicting_fields_require_choices_and_audition_is_read_only() {
    let (_tmp, mut s) = open("review");
    run(&mut s, json!({"action":"branch.create","name":"Alt"}));
    change(&mut s, json!({"pan":0.2,"gain_db":-5.}));
    run(&mut s, json!({"action":"branch.switch","name":"Alt"}));
    change(&mut s, json!({"pan":-0.2,"gain_db":-8.}));
    let mut args =
        json!({"action":"branch.merge","base":s.revision(),"kind":"merge","name":"main"});
    let head = s.revision();
    assert!(command(&mut s, &args).is_err());
    let (a, b) = pair(&s, &args).unwrap();
    assert_eq!(a.tracks["trk_a"].gain_db, -8.);
    assert_eq!(b.tracks["trk_a"].gain_db, -5.);
    assert_eq!(s.revision(), head);
    args["choices"] = json!({"/tracks/trk_a/pan":"theirs","/tracks/trk_a/gain_db":"ours"});
    command(&mut s, &args).unwrap();
    assert_eq!(s.project.tracks["trk_a"].pan, 0.2);
    assert_eq!(s.project.tracks["trk_a"].gain_db, -8.);
}
#[test]
fn random_independent_note_track_and_lane_edits_commute() {
    let base = project();
    for i in 0..if cfg!(debug_assertions) { 50 } else { 2048 } {
        let [x, y, k, l] = alujo_dsp::random::philox(412, 28, i, 0);
        let mut a = base.clone();
        let mut b = base.clone();
        a.tracks.get_mut("trk_a").unwrap().pan = (x % 100) as f64 / 100.;
        b.tracks.get_mut("trk_a").unwrap().gain_db = -((y % 120) as f64);
        a.contents
            .get_mut("cnt_a")
            .unwrap()
            .notes
            .get_mut("not_a")
            .unwrap()
            .key = (k % 128) as u8;
        b.contents
            .get_mut("cnt_a")
            .unwrap()
            .notes
            .get_mut("not_b")
            .unwrap()
            .key = (l % 128) as u8;
        a.lanes.get_mut("lan_a").unwrap().points[(k % 3) as usize].value = 0.4;
        b.lanes.get_mut("lan_a").unwrap().points[3 + (l % 3) as usize].value = -0.4;
        let (one, r) = three_way(&base, &a, &b, &Value::Null).unwrap();
        let (two, t) = three_way(&base, &b, &a, &Value::Null).unwrap();
        assert_eq!(r["unresolved"], 0);
        assert_eq!(r, t);
        assert_eq!(one, two);
        one.validate().unwrap();
        assert_eq!(one.contents["cnt_a"].notes["not_b"].key, (l % 128) as u8);
        assert_eq!(one.lanes["lan_a"].points.len(), 6);
    }
}
#[test]
fn intervals_delete_edit_and_structural_conflicts() {
    let base = project();
    let mut a = base.clone();
    let mut b = base.clone();
    a.lanes.get_mut("lan_a").unwrap().points.drain(1..4);
    b.lanes.get_mut("lan_a").unwrap().points[2].value = 0.6;
    a.contents.get_mut("cnt_a").unwrap().notes.remove("not_a");
    b.contents
        .get_mut("cnt_a")
        .unwrap()
        .notes
        .get_mut("not_a")
        .unwrap()
        .key = 74;
    let (_, r) = three_way(&base, &a, &b, &Value::Null).unwrap();
    assert_eq!(r["unresolved"], 2);
    assert!(r.to_string().contains("100..300"));
    let (p, _) = three_way(&base, &a, &b, &json!({"*":"theirs"})).unwrap();
    assert_eq!(p, b);
    let mut a = base.clone();
    a.tracks.remove("trk_b");
    a.sends.clear();
    b.tracks.get_mut("trk_a").unwrap().output = "trk_b".into();
    let (p, r) = three_way(&base, &a, &b, &Value::Null).unwrap();
    assert_eq!(r["conflicts"][0]["path"], "/project");
    p.validate().unwrap();
}
#[test]
fn snapshot_partial_recall_and_undo_after_restart() {
    let (tmp, mut s) = open("mix");
    run(
        &mut s,
        json!({"action":"mixer.save","name":"Start","devices":["dev_a"]}),
    );
    change(&mut s, json!({"pan":0.8,"gain_db":-9.,"name":"Later"}));
    s.apply(json!([{"op":"send.update","id":"snd_a","value":{"gain_db":-3.}},{"op":"device.update","id":"dev_a","value":{"params":{"attack":0.4}}}]),false).unwrap();
    drop(s);
    let mut s = Store::open(&tmp.0, true).unwrap();
    let prior = s.project.clone();
    let args = json!({"action":"mixer.recall","name":"Start","kind":"snapshot","base":s.revision(),"fields":["level","sends","param.attack"],"tracks":["trk_a"]});
    let (_, preview) = pair(&s, &args).unwrap();
    assert_eq!(s.project.hash(), prior.hash());
    command(&mut s, &args).unwrap();
    assert_eq!(*s.project, preview);
    assert_eq!(s.project.sends["snd_a"].gain_db, 0.);
    assert_eq!(s.project.devices["dev_a"].params["attack"], 0.2);
    assert_eq!(s.project.tracks["trk_a"].gain_db, 0.);
    assert_eq!(s.project.tracks["trk_a"].pan, 0.8);
    assert_eq!(s.project.tracks["trk_a"].name, "Later");
    s.apply(json!([{"op":"history.undo"}]), false).unwrap();
    assert_eq!(*s.project, prior);
}
#[test]
fn comparison_preserves_alignment_extends_short_side_and_rejects_silence() {
    for rate in [44100, 48000, 96000] {
        let signal: Vec<_> = (0..rate)
            .map(|i| {
                [if i < 800 {
                    0.
                } else if i % 100 < 50 {
                    0.8
                } else {
                    -0.8
                }; 2]
            })
            .collect();
        let soft = signal[..signal.len() - 3000]
            .iter()
            .map(|s| [s[0] * 0.12; 2])
            .collect();
        let result = match_levels(rate, signal, soft).unwrap();
        assert!(result.report["difference_lu"].as_f64().unwrap() <= 0.1);
        assert_eq!(result.a.len(), result.b.len());
        for side in [&result.a, &result.b] {
            assert_eq!(side.iter().position(|s| s[0] != 0.), Some(800))
        }
        assert_eq!(result.b.last(), Some(&[0.; 2]));
    }
    assert!(match_levels(48000, vec![[0.; 2]; 48000], vec![]).is_err());
}
