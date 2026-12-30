use alujo_studio::{
    export::{self, Settings},
    inspect,
    model::*,
    ops, song,
    store::Store,
};
use serde_json::{Value, json};
use std::{fs, io::Write, path::PathBuf};

struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("alujo-{}-{tag}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn reversible_generated_sequences() {
    let base = Project::default();
    let start = json!(base);
    let expected = base.hash();
    let count = if cfg!(debug_assertions) { 100 } else { 100_000 };
    let mut aggregate = blake3::Hasher::new();
    for i in 0..count {
        let [a, b, c, d] = alujo_dsp::random::philox(238, 777, i, 0);
        let mut seq = vec![
            json!({"op":"project.set","value":{"seed":a,"name":format!("Song {d}")}}),
            json!({"op":"track.create","id":"trk_test","value":{"pan":b as f64/u32::MAX as f64*2.-1.}}),
            json!({"op":"content.create","id":"cnt_test"}),
            json!({"op":"notes.add","id":"cnt_test","notes":[{"key":c%128,"at":d%60000,"length":1+a%15360}]}),
            json!({"op":"clip.create","value":{"track":"trk_test","content":"cnt_test"}}),
        ];
        for j in 0..(b % 6) {
            let [choice, x, _, _] = alujo_dsp::random::philox(a, c, i, u64::from(j));
            seq.push(match choice%6{
                0=>json!({"op":"track.update","id":"trk_test","value":{"gain_db":-(x as f64%120.)}}),
                1=>json!({"op":"device.insert","track":"trk_test","value":{"kind":"utility"}}),
                2=>json!({"op":"section.create","value":{"at":x%500000}}),
                3=>json!({"op":"notes.transform","id":"cnt_test","shift":x%128}),
                4=>json!({"op":"tempo.write","value":[{"bpm":60+x%160}]}),
                _=>json!({"op":"track.duplicate","id":"trk_test"}),
            });
        }
        let p = ops::edit(&base, &mut seq, i + 1).unwrap();
        let back: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        let hash = p.hash();
        assert_eq!(back.hash(), hash);
        aggregate.update(hash.as_bytes());
        let mut doc = start.clone();
        let changes = ops::diff(&start, &json!(back));
        for c in &changes {
            c.apply(&mut doc).unwrap();
        }
        assert_eq!(doc, json!(p));
        for c in changes.iter().rev() {
            c.reverse().apply(&mut doc).unwrap();
        }
        assert_eq!(
            serde_json::from_value::<Project>(doc).unwrap().hash(),
            expected
        );
    }
    if !cfg!(debug_assertions) {
        assert_eq!(
            aggregate.finalize().to_string(),
            "cf8122a726ff6e82b6f11cf1ff10ff401e3525c8169f75b9f0f23976b26eecc8"
        );
    }
}

#[test]
fn transactional_rebase_and_history() {
    let dir = Temp::new("history");
    let mut s = Store::create(&dir.0, Project::default()).unwrap();
    assert!(matches!(Store::open(&dir.0,false),Err(e) if e.code=="E_BUSY"));
    let make = json!([{"op":"track.create","id":"trk_bass"}]);
    let preview = s.apply(make.clone(), true).unwrap();
    assert_eq!(s.revision(), 0);
    let create = s.apply(make, false).unwrap();
    assert_eq!(create["diff"], preview["diff"]);
    let change = |base, value: Value| json!({"base":base,"author":"sam","ops":[{"op":"track.update","id":"trk_bass","value":value}]});
    s.apply(change(1, json!({"pan":0.5})), false).unwrap();
    assert_eq!(
        s.apply(change(1, json!({"mute":true})), false).unwrap()["rebased"],
        true
    );
    for op in [
        change(1, json!({"pan":0.0})),
        json!({"base":1,"ops":[{"op":"track.duplicate","id":"trk_bass"}]}),
    ] {
        let err = s.apply(op, false).unwrap_err();
        assert_eq!(err.code, "E_CONFLICT");
        assert!(err.message.contains("tracks.trk_bass.pan by sam at 2"));
    }
    let last = s.project.hash();
    let act = |name| json!([{"op":name}]);
    for _ in 0..3 {
        s.apply(act("history.undo"), false).unwrap();
    }
    assert_eq!(s.project.hash(), Project::default().hash());
    for _ in 0..3 {
        s.apply(act("history.redo"), false).unwrap();
    }
    assert_eq!(s.project.hash(), last);
    drop(s);
    fs::write(dir.0.join("project.json"), "{}").unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(dir.0.join("ops.jsonl"))
        .unwrap()
        .write_all(b"{\"rev")
        .unwrap();
    let s = Store::open(&dir.0, false).unwrap();
    assert_eq!(s.project.hash(), last);
    assert_eq!(s.warnings.len(), 2);
    drop(s);
    let log = dir.0.join("ops.jsonl");
    fs::write(
        &log,
        fs::read_to_string(&log).unwrap().replacen("sam", "tam", 1),
    )
    .unwrap();
    assert!(matches!(Store::open(&dir.0,true),Err(e) if e.code=="E_VERIFY"));
}

#[test]
fn validation_is_atomic_and_cascade_is_explicit() {
    let dir = Temp::new("invalid");
    let mut s = Store::create(&dir.0, Project::default()).unwrap();
    for id in ["bad", "trk_a", "trk_.."] {
        let edit = json!([{"op":"track.create","id":"trk_a"},{"op":"track.create","id":id}]);
        assert!(s.apply(edit, false).is_err());
        assert_eq!(s.revision(), 0);
    }
    s.apply(json!([{"op":"track.create","id":"trk_a","value":{"output":"trk_b"}},{"op":"track.create","id":"trk_b","value":{"kind":"group"}}]),false).unwrap();
    let cycle = json!([{"op":"track.route","id":"trk_b","value":{"output":"trk_a"}}]);
    assert_eq!(s.apply(cycle, false).unwrap_err().code, "E_CYCLE");
    let mut remove = json!([{"op":"track.delete","id":"trk_b"}]);
    assert!(s.apply(remove.clone(), false).is_err());
    remove[0]["cascade"] = true.into();
    s.apply(remove, false).unwrap();
    assert_eq!(s.project.tracks["trk_a"].output, "master");
    let hash = s.project.hash();
    s.project.comments.insert("x".into(), "comment".into());
    s.project.tracks.get_mut("trk_a").unwrap().pan = -0.;
    assert_eq!(s.project.hash(), hash);
}

#[test]
fn verified_output_is_checked_against_disk() {
    let dir = Temp::new("verify");
    let p = song::generate(42, 2, 1, 24000).unwrap();
    let s = Store::create(&dir.0, p).unwrap();
    let opt = Settings {
        verified: true,
        stems: true,
        ..Default::default()
    };
    let info = export::export(&s, &opt, None).unwrap();
    drop(s);
    let archived = dir.0.join(info["receipt"].as_str().unwrap());
    assert!(archived.starts_with(dir.0.join("receipts")));
    assert_eq!(
        export::verify(&archived).unwrap()["pcm_hash"],
        info["pcm_hash"]
    );
    let receipt = dir.0.join("receipt.json");
    assert_eq!(
        export::verify(&receipt).unwrap()["pcm_hash"],
        info["pcm_hash"]
    );
    let path = dir.0.join(info["outputs"][1]["file"].as_str().unwrap());
    let mut bytes = fs::read(&path).unwrap();
    *bytes.last_mut().unwrap() ^= 4;
    fs::write(path, bytes).unwrap();
    assert_eq!(export::verify(&receipt).unwrap_err().code, "E_VERIFY");
    let mut s = Store::open(&dir.0, true).unwrap();
    let missing = "a".repeat(64);
    s.project.assets.insert(missing.clone(), Asset::default());
    let err = s.check_assets().unwrap_err();
    assert_eq!(err.code, "E_ASSET_MISSING");
    assert!(err.message.contains(&missing));
}

#[test]
fn note_analysis_locates_an_accidental() {
    let mut batch = vec![
        json!({"op":"track.create","id":"trk_keys"}),
        json!({"op":"content.create","id":"cnt_riff"}),
        json!({"op":"notes.add","id":"cnt_riff","notes":[{"key":60},{"key":61,"at":42}]}),
        json!({"op":"clip.create","id":"clp_a","value":{"track":"trk_keys","content":"cnt_riff"}}),
    ];
    let p = ops::edit(&Project::default(), &mut batch, 1).unwrap();
    let mut analysis = json!({"findings":[]});
    inspect::notes(&p, &mut analysis);
    assert_eq!(analysis["notes"]["key_fit"], 0.5);
    assert_eq!(analysis["findings"][0]["finding"], "wrong_key");
    assert_eq!(analysis["findings"][0]["at"], 42);
}
