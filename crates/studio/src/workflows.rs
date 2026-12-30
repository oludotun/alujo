use super::*;
use alujo_time::PPQ;
use audio::read;
use model::Project;
use schema::generate;
use serde_json::json;
use std::fs;
use store::Store;
#[test]
fn generated_history_applies() {
    let root = std::env::temp_dir().join(format!("alujo-schema-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let mut s = Store::create(&root, Project::default()).unwrap();
    for name in ["track.create", "history.undo", "history.redo"] {
        s.apply(json!([generate(name, 0).unwrap()]), false).unwrap();
    }
    assert!(s.project.tracks.contains_key("trk_new"));
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

/// The project cache stores only the decoded WAVs. Replaying the receipt
/// must succeed without consulting the compressed sources.
#[test]
fn native_import_verified_flac_and_replay() {
    use crate::{
        export::{self, Settings},
        formats,
        model::Project,
        store::Store,
    };
    let root = std::env::temp_dir().join(format!("alujo-compressed-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let mut project = Project::default();
    let mut store = Store::create(&root, project.clone()).unwrap();
    for name in ["mono.mp3", "stereo.ogg"] {
        let report = formats::import(
            &root,
            &mut project,
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../analysis/src/audio/fixtures")
                .join(name),
        )
        .unwrap();
        store.imported(project.clone(), report).unwrap();
    }
    assert_eq!(project.assets.len(), 2);
    for hash in project.assets.keys() {
        let path = root.join("assets").join(format!("{hash}.wav"));
        let (rate, pcm) = read(&path).unwrap();
        assert_eq!(rate, project.sample_rate);
        assert_eq!(&alujo_kernel::pcm_hash(rate, &pcm).to_string(), hash);
    }
    let options = Settings {
        verified: true,
        format: "flac".into(),
        stems: true,
        ..Settings::default()
    };
    let info = export::export(&store, &options, None).unwrap();
    drop(store);
    let receipt = root.join("receipt.json");
    let result = export::verify(&receipt).unwrap();
    assert_eq!(result["pcm_hash"], info["pcm_hash"]);
    assert_eq!(result["files"], 3);
    let path = root.join(info["outputs"][0]["file"].as_str().unwrap());
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[26] ^= 1;
    std::fs::write(path, bytes).unwrap();
    assert_eq!(export::verify(&receipt).unwrap_err().code, "E_VERIFY");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn quick_export_is_flagged_and_cannot_be_verified() {
    use crate::{
        export::{Settings, export},
        store::Store,
    };
    let dir = std::env::temp_dir().join(format!("alujo-preview-{}", std::process::id()));
    let p = crate::song::generate(104, 1, 6, 8000).unwrap();
    let store = Store::create(&dir, p).unwrap();
    let mut options = Settings {
        quick: true,
        verified: true,
        range: Some([20 * PPQ, 22 * PPQ]),
        stems: true,
        dry: true,
        through_master: true,
        ..Default::default()
    };
    let err = export(&store, &options, None).unwrap_err();
    assert_eq!(err.code, "E_SCHEMA");
    assert_eq!(err.path, "quick");
    assert!(!store.root.join("receipt.json").exists());
    options.verified = false;
    let reply = export(&store, &options, None).unwrap();
    assert_eq!(reply["approximate"], true);
    assert_eq!(reply["outputs"].as_array().unwrap().len(), 7);
    for item in reply["outputs"].as_array().unwrap() {
        assert_eq!(item["frames"], 8000);
    }
    assert!(reply.get("receipt").is_none());
    drop(store);
    fs::remove_dir_all(dir).unwrap();
}
