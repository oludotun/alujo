use alujo_studio::{
    export::{self, Disclosures, Settings},
    formats,
    model::*,
    ops,
    provenance::Index,
    store::Store,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("alujo-origins-{}-{tag}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}

fn add(p: &mut Project, tag: &str, hash: &str, kind: &str) {
    let track = format!("trk_{tag}");
    let content = format!("cnt_{tag}");
    p.tracks.insert(
        track.clone(),
        Track {
            kind: "audio".into(),
            ..Default::default()
        },
    );
    p.contents.insert(
        content.clone(),
        Content {
            asset: Some(hash.into()),
            ..Default::default()
        },
    );
    p.clips.insert(
        format!("clp_{tag}"),
        Clip {
            track,
            content,
            length: 1536,
            ..Default::default()
        },
    );
    let mut origin = json!({"kind":kind,"assets":[hash],"parents":[]});
    if kind == "generated" {
        origin["model"] = json!("fixture");
    }
    p.origins.insert(format!("ori_{tag}"), origin);
}

fn fixture() -> Project {
    let mut p = Project::default();
    for (tag, kind) in [("a", "recording"), ("b", "generated")] {
        let hash = tag.repeat(64);
        p.assets.insert(
            hash.clone(),
            Asset {
                frames: 2400,
                ..Default::default()
            },
        );
        add(&mut p, tag, &hash, kind);
    }
    p.validate().unwrap();
    p
}

#[test]
fn split_then_unlink_keeps_the_source_and_selection_excludes_other_tracks() {
    let p = fixture();
    let mut p = ops::edit(
        &p,
        &mut [
            json!({"op":"clip.split","id":"clp_a","new_id":"clp_tail","at":768}),
            json!({"op":"clip.unlink","id":"clp_tail"}),
        ],
        1,
    )
    .unwrap();
    let index = Index::new(&p).unwrap();
    assert_ne!(p.clips["clp_a"].content, p.clips["clp_tail"].content);
    assert_eq!(index.clips["clp_a"], index.clips["clp_tail"]);
    let settings = Settings {
        range: Some([768, 1536]),
        tracks: vec!["trk_a".into()],
        ..Default::default()
    };
    let record = Disclosures::new(&p, &settings)
        .unwrap()
        .output("master", "fixture");
    assert_eq!(record["original_recordings"], json!(["clp_tail"]));
    assert!(record["origins"].get("ori_b").is_none());
    p.tracks.get_mut("trk_b").unwrap().solo = true;
    let data = Index::new(&p).unwrap().disclosure(&p, "master", None);
    assert_eq!(data["generated"], json!(["clp_b"]));
    assert_eq!(data["contains_original_recording"], false);
}

#[test]
fn merge_then_resample_keeps_both_parents_through_undo_and_replay() {
    let dir = Temp::new("merge");
    let mut s = Store::create(&dir.0, Project::default()).unwrap();
    let mut p = s.project.clone();
    for (i, tag, kind) in [(1, "a", "recording"), (2, "b", "generated")] {
        let key =
            formats::stage_pcm(&dir.0, &mut p, tag.into(), &[[i as f32 / 16.; 2]; 2400]).unwrap();
        add(&mut p, tag, &key, kind);
    }
    let key = formats::stage_pcm(&dir.0, &mut p, "mix".into(), &[[3. / 16.; 2]; 2400]).unwrap();
    s.imported(p, json!({})).unwrap();
    let before = s.project.hash();
    let ops = json!([
        {"op":"asset.derive","track":"master","id":key,"method":"merge"},
        {"op":"track.delete","id":"trk_a","cascade":true},
        {"op":"track.delete","id":"trk_b","cascade":true},
        {"op":"track.create","id":"trk_out","value":{"kind":"audio"}},
        {"op":"content.create","id":"cnt_out","value":{"asset":key}},
        {"op":"clip.create","id":"clp_out","value":{"content":"cnt_out","track":"trk_out","length":1536}}
    ]);
    let preview = s.apply(ops.clone(), true).unwrap();
    assert_eq!(before, s.project.hash());
    s.apply(ops, false).unwrap();
    assert_eq!(preview["project_hash"], s.project.hash());
    s.apply(json!([{"op":"history.undo"}]), false).unwrap();
    assert_eq!(s.project.hash(), before);
    s.apply(json!([{"op":"history.redo"}]), false).unwrap();
    drop(s);
    let s = Store::open(&dir.0, true).unwrap();
    let index = Index::new(&s.project).unwrap();
    let data = index.disclosure(&s.project, "master", None);
    let id = data["parts"]["clp_out"]["origins"][0].as_str().unwrap();
    assert_eq!(data["origins"][id]["parents"], json!(["ori_a", "ori_b"]));
    assert_eq!(data["generated"], data["original_recordings"]);
    assert_eq!(data["generated"], json!(["clp_out"]));
    let mut sampler = Project {
        assets: s.project.assets.clone(),
        origins: s.project.origins.clone(),
        ..Default::default()
    };
    let mut edits = [
        json!({"op":"track.create","id":"trk_test"}),
        json!({"op":"content.create","id":"cnt_test","value":{"notes":{"not_one":{"key":60}}}}),
        json!({"op":"device.insert","track":"trk_test","value":{"kind":"sampler","regions":[{"asset":key}]}}),
        json!({"op":"clip.create","id":"clp_test","value":{"track":"trk_test","content":"cnt_test"}}),
    ];
    sampler = ops::edit(&sampler, &mut edits, 1).unwrap();
    let data = Index::new(&sampler)
        .unwrap()
        .disclosure(&sampler, "master", None);
    assert_eq!(data["contains_generated"], true);
    assert_eq!(data["contains_original_recording"], true);
}

#[test]
fn invalid_parents_fail_closed_and_original_flags_can_only_accumulate() {
    let mut p = fixture();
    p.origins.get_mut("ori_b").unwrap()["parents"] = json!(["missing"]);
    assert!(Index::new(&p).is_err());
    p.origins.get_mut("ori_b").unwrap()["parents"] = json!(["ori_b"]);
    assert!(Index::new(&p).is_err());
    p.origins.get_mut("ori_b").unwrap()["parents"] = json!(["ori_a"]);
    p.origins.get_mut("ori_b").unwrap()["contains_original_recording"] = json!(false);
    let data = Index::new(&p).unwrap().disclosure(&p, "trk_b", None);
    assert_eq!(data["contains_original_recording"], true);
    assert_eq!(data["contains_generated"], true);
}

#[test]
fn disclosure_is_verified_and_old_receipts_still_replay() {
    let dir = Temp::new("receipt");
    let p = Project {
        length: 1536,
        ..Default::default()
    };
    let store = Store::create(&dir.0, p).unwrap();
    let reply = export::export(
        &store,
        &Settings {
            verified: true,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    drop(store);
    let path = dir.0.join("receipt.json");
    let output = dir.0.join(reply["provenance"]["file"].as_str().unwrap());
    assert!(export::verify(&path).is_ok());
    fs::write(&output, b"{}").unwrap();
    assert_eq!(export::verify(&path).unwrap_err().code, "E_VERIFY");
    let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    old["format"] = json!(1);
    old["outputs"][0]
        .as_object_mut()
        .unwrap()
        .remove("provenance");
    fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    assert_eq!(export::verify(&path).unwrap()["verified"], true);
}
