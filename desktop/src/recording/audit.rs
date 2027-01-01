//! Regression probes for recovery faults. Use a fresh temporary project per case.
use super::{disk, sessions};
use alujo_studio::{model::Project, store::Store};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn edit(store: &mut Store, name: &str) {
    store
        .apply(json!([{"op":"project.set","value":{"name":name}}]), false)
        .unwrap();
}

fn seed(path: &Path) {
    let mut s = Store::create(path, Project::default()).unwrap();
    edit(&mut s, "alpha");
    s.checkpoint().unwrap();
}

fn damage(bytes: &mut [u8]) {
    let i = bytes.windows(5).position(|w| w == b"alpha").unwrap();
    bytes[i] = b'z';
}

fn journal(root: &Path) -> Value {
    let mut report = json!({});
    for case in [
        "torn_append",
        "bad_snapshot",
        "lost_delimiter",
        "lost_record",
        "bad_record",
        "bad_prefix_and_tail",
    ] {
        let dir = root.join(case);
        seed(&dir);
        let path = dir.join("ops.jsonl");
        let snapshot = dir.join("project.json");
        let mut bytes = fs::read(&path).unwrap();
        match case {
            "torn_append" => bytes.extend_from_slice(b"{\"revision\":2"),
            "bad_snapshot" => fs::write(&snapshot, b"broken").unwrap(),
            "lost_delimiter" => {
                assert_eq!(bytes.pop(), Some(b'\n'));
            }
            "lost_record" => bytes.truncate(bytes.iter().position(|b| *b == b'\n').unwrap() + 1),
            "bad_record" => damage(&mut bytes),
            _ => {
                damage(&mut bytes);
                bytes.extend_from_slice(b"{\"revision\":2");
            }
        }
        fs::write(&path, &bytes).unwrap();
        let previous = fs::read(&snapshot).unwrap();
        if case != "bad_snapshot" {
            let snap: Value = serde_json::from_slice(&previous).unwrap();
            assert_eq!(snap["revision"], 1);
            assert_eq!(snap["project"]["name"], "alpha");
        }
        let mut row = match Store::open(&dir, false) {
            Ok(s) => {
                json!({"revision":s.revision(),"alpha":s.project.name=="alpha","warnings":s.warnings})
            }
            Err(e) => json!({"open_error":e.code}),
        };
        row["journal_rewritten"] = json!(fs::read(&path).unwrap() != bytes);
        row["snapshot_rewritten"] = json!(fs::read(snapshot).unwrap() != previous);
        match case {
            "torn_append" => {
                assert_eq!(row["revision"], 1);
                assert_eq!(row["alpha"], true);
                let tail = &bytes[bytes.len() - 13..];
                let copy = dir.join(format!("ops.uncommitted-{}.bin", blake3::hash(tail)));
                assert_eq!(fs::read(copy).unwrap(), tail);
                assert_eq!(fs::read(&path).unwrap(), bytes[..bytes.len() - 13]);
                row["suffix_saved"] = json!(true);
            }
            "bad_snapshot" => {
                assert_eq!(row["alpha"], true);
                assert_eq!(row["revision"], 1);
                assert_eq!(row["journal_rewritten"], false);
            }
            _ => {
                assert_eq!(row["open_error"], "E_VERIFY");
                assert_eq!(row["journal_rewritten"], false);
                assert_eq!(row["snapshot_rewritten"], false);
                let e = Store::open(&dir, true).err().unwrap();
                assert_eq!(e.code, "E_VERIFY");
                if case.starts_with("lost") {
                    assert!(e.message.contains("revision 1") && e.message.contains("revision 0"));
                }
                assert_eq!(fs::read(&path).unwrap(), bytes);
                assert_eq!(fs::read(dir.join("project.json")).unwrap(), previous);
                row["replay_error"] = json!(e.code);
            }
        }
        report[case] = row;
    }
    report
}

fn writers(root: &Path) -> Value {
    let dir = root.join("handoff");
    seed(&dir);
    let mut first = Store::open(&dir, false).unwrap();
    let busy = Store::open(&dir, false).err().map(|e| e.code);
    first.suspend().unwrap();
    let mut second = Store::open(&dir, false).unwrap();
    edit(&mut second, "bravo");
    let busy_resume = first.resume().err().map(|e| e.code);
    drop(second);
    first.resume().unwrap();
    let caught_up = first.project.name == "bravo" && first.revision() == 2;
    let stale = first
        .apply(
            json!({"base":1,"ops":[{"op":"project.set","value":{"name":"stale"}}]}),
            false,
        )
        .err()
        .map(|e| e.code);
    first.suspend().unwrap();
    let path = dir.join("ops.jsonl");
    let mut data = fs::read(&path).unwrap();
    damage(&mut data);
    fs::write(&path, data).unwrap();
    let err = first.resume().unwrap_err();
    assert_eq!(err.code, "E_VERIFY");
    let accepted = first
        .apply(
            json!([{"op":"project.set","value":{"name":"charlie"}}]),
            false,
        )
        .is_ok();
    drop(first);
    let replay = Store::open(&dir, true).err().map(|e| e.code);
    assert_eq!(busy.as_deref(), Some("E_BUSY"));
    assert_eq!(busy_resume.as_deref(), Some("E_BUSY"));
    assert_eq!(stale.as_deref(), Some("E_CONFLICT"));
    assert_eq!(replay.as_deref(), Some("E_VERIFY"));
    assert!(caught_up && !accepted);
    json!({"second_writer":busy,"resume_while_busy":busy_resume,"cooperative_refresh":caught_up,
        "overlapping_edit":stale,"corrupt_prefix_error":err.code,"accepted_after_damage":accepted,"replay_error":replay})
}

fn takes(root: &Path) -> Value {
    let dir = root.join("takes");
    let mut s = Store::create(&dir, Project::default()).unwrap();
    let mut files = disk::Takes::create(&dir, "synthetic", 48000, &[0, 1]).unwrap();
    for _ in 0..512 {
        files.append(&[0.125, -0.25]).unwrap();
    }
    files.timing(128, 73, None, None, &[]).unwrap();
    let busy_hidden = sessions::list(&dir).is_empty();
    let take = files.finish(None).unwrap();
    let original = sessions::list(&dir).pop().unwrap();
    assert_eq!(original.latency, 73);
    let ch = take.join("input-02.wav");
    let good_wav = fs::read(&ch).unwrap();
    let valid_timing = fs::read(take.join("timing.json")).unwrap();
    fs::write(take.join("timing.json"), b"{").unwrap();
    let timing = sessions::list(&dir).pop().unwrap();
    assert!(!timing.timing_valid && timing.warning.contains("damaged"));
    assert!(sessions::commit(&mut s, &timing.id, Default::default(), 0).is_err());
    fs::remove_file(take.join("timing.json")).unwrap();
    let absent = sessions::list(&dir).pop().unwrap();
    assert!(absent.warning.contains("missing") && !absent.timing_valid);
    fs::write(take.join("timing.json"), valid_timing).unwrap();
    // Change one finite float without touching the length or RF64 header.
    let mut wav = good_wav.clone();
    wav[80..84].copy_from_slice(&0.5f32.to_le_bytes());
    fs::write(&ch, &wav).unwrap();
    let changed = sessions::list(&dir).pop().unwrap();
    assert_eq!(changed.latency, 73);
    let mut copy = Store::create(&root.join("changed-take"), Project::default()).unwrap();
    let dest = copy.root.join("recording").join(&changed.id);
    fs::create_dir_all(&dest).unwrap();
    for item in fs::read_dir(&take).unwrap() {
        let f = item.unwrap();
        fs::copy(f.path(), dest.join(f.file_name())).unwrap();
    }
    let drift = sessions::commit(&mut copy, &changed.id, Default::default(), 0).unwrap_err();
    assert_eq!(drift.code, "E_VERIFY");
    assert_eq!(copy.revision(), 0);
    assert!(copy.project.assets.is_empty());
    fs::write(&ch, &good_wav[..80 + 400 * 4 + 2]).unwrap();
    let partial = sessions::list(&dir).pop().unwrap();
    let missing = take.join("input-01.wav");
    let source = fs::read(&missing).unwrap();
    fs::remove_file(&missing).unwrap();
    let remaining = sessions::list(&dir).pop().unwrap();
    assert_eq!(remaining.inputs, [2]);
    assert!(remaining.warning.contains("Input 1 missing"));
    assert!(sessions::commit(&mut s, &remaining.id, Default::default(), 0).is_err());
    fs::write(&missing, &source).unwrap();
    assert!(sessions::commit(&mut s, &partial.id, review(&remaining), 0).is_err());
    sessions::commit(&mut s, &partial.id, review(&partial), 0).unwrap();
    let stopped = s.project.origins.values().next().unwrap()["first_unavailable_frame"].clone();
    let duplicate = sessions::commit(&mut s, &partial.id, Default::default(), 1)
        .err()
        .map(|e| e.code);
    s.check_assets().unwrap();
    let asset = s.project.assets.keys().next().unwrap().to_owned();
    let path = dir.join("assets").join(format!("{asset}.wav"));
    let intact = fs::read(&path).unwrap();
    let mut bytes = intact.clone();
    let last = bytes.len() - 4;
    bytes[last..].copy_from_slice(&0.75f32.to_le_bytes());
    fs::write(&path, &bytes).unwrap();
    let damaged = s.check_assets().err().map(|e| e.code);
    s.apply(
        json!({"author":"desktop","ops":[{"op":"history.undo","batch":1}]}),
        false,
    )
    .unwrap();
    let history = json!({"author":"desktop","ops":[{"op":"history.redo","batch":2}]});
    let before = fs::read(dir.join("ops.jsonl")).unwrap();
    assert_eq!(
        s.apply(history.clone(), false).unwrap_err().code,
        "E_VERIFY"
    );
    fs::remove_file(&path).unwrap();
    let after_undo = s.check_current_assets().is_ok();
    assert_eq!(s.check_assets().unwrap_err().code, "E_ASSET_MISSING");
    let redo = s.apply(history.clone(), false).unwrap_err();
    assert_eq!(redo.code, "E_ASSET_MISSING");
    assert!(redo.message.contains(&asset));
    assert_eq!(s.revision(), 2);
    assert_eq!(fs::read(dir.join("ops.jsonl")).unwrap(), before);
    s.check_current_assets().unwrap();
    let raw_intact = fs::read(missing).unwrap() == source
        && fs::read(ch).unwrap() == good_wav[..80 + 400 * 4 + 2];
    drop(s);
    let mut reopened = Store::open(&dir, true).unwrap();
    let replay_check = reopened.check_assets().err().map(|e| e.code);
    assert_eq!(replay_check.as_deref(), Some("E_ASSET_MISSING"));
    assert!(raw_intact && busy_hidden && after_undo);
    assert_eq!(reopened.revision(), 2);
    fs::write(path, intact).unwrap();
    reopened.apply(history, false).unwrap();
    reopened.check_assets().unwrap();
    assert_eq!(reopened.revision(), 3);
    assert_eq!(partial.frames, 400);
    assert!(partial.interrupted);
    assert_eq!(stopped, 400);
    assert_eq!(duplicate.as_deref(), Some("E_RECORD"));
    assert_eq!(damaged.as_deref(), Some("E_VERIFY"));
    json!({"active_hidden":busy_hidden,"timing_damaged":{"latency":timing.latency,"warning":timing.warning,"interrupted":timing.interrupted},
        "changed_sample_error":drift.code,"changed_sample_revision":copy.revision(),
        "partial_frames":partial.frames,"interrupted":partial.interrupted,"first_unavailable":stopped,
        "surviving_inputs":remaining.inputs,"duplicate_error":duplicate,"damaged_asset":damaged,
        "undo_assets_ok":after_undo,"redo_after_repair":reopened.revision(),"redo_error":redo.code,"replay_asset_error":replay_check,"raw_intact":raw_intact})
}

fn review(session: &sessions::Session) -> sessions::Placement {
    sessions::Placement {
        recovery: session.recovery.clone(),
        ..Default::default()
    }
}

#[test]
fn interrupted_checkpoint_verifies_covered_audio_before_salvage() {
    let root = super::tests::scratch();
    let mut store = Store::create(&root, Project::default()).unwrap();
    let mut files = disk::Takes::create(&root, "scratch", 48000, &[0]).unwrap();
    for _ in 0..17000 {
        files.append(&[0.25]).unwrap();
    }
    files.checkpoint().unwrap();
    files.append(&[0.5]).unwrap();
    drop(files);
    let session = sessions::list(&root).pop().unwrap();
    assert!(session.warning.contains("frame 17000"));
    assert_eq!(session.frames, 17001);
    assert!(!session.timing_valid);
    let wav = root
        .join("recording")
        .join(&session.id)
        .join("input-01.wav");
    let original = fs::read(&wav).unwrap();
    let mut corrupt = original.clone();
    corrupt[80] ^= 1;
    fs::write(&wav, corrupt).unwrap();
    let e = sessions::commit(&mut store, &session.id, review(&session), 0).unwrap_err();
    assert_eq!(e.code, "E_VERIFY");
    assert_eq!(store.revision(), 0);
    fs::write(&wav, original).unwrap();
    sessions::commit(&mut store, &session.id, review(&session), 0).unwrap();
    store.check_assets().unwrap();
    drop(store);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn complete_legacy_and_missing_input_placement() {
    for mode in ["complete", "legacy", "missing", "timing", "manifest"] {
        let root = super::tests::scratch();
        let mut store = Store::create(&root, Project::default()).unwrap();
        let mut files = disk::Takes::create(&root, "scratch", 48000, &[4, 1]).unwrap();
        for _ in 0..256 {
            files.append(&[0.1, -0.2]).unwrap();
        }
        files.checkpoint().unwrap();
        files
            .timing(128, 73, None, None, &["first".into(), "second".into()])
            .unwrap();
        let dir = files.finish(None).unwrap();
        match mode {
            "legacy" => {
                let header = dir.join("session.json");
                let mut meta: Value = serde_json::from_slice(&fs::read(&header).unwrap()).unwrap();
                meta["version"] = json!(1);
                fs::write(header, serde_json::to_vec(&meta).unwrap()).unwrap();
                fs::remove_file(dir.join("checkpoint.json")).unwrap();
                fs::write(dir.join("result.json"), br#"{"frames":256,"error":null}"#).unwrap();
            }
            "missing" => fs::remove_file(dir.join("input-05.wav")).unwrap(),
            "timing" => {
                let path = dir.join("timing.json");
                let mut meta: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                meta["input_latency"] = json!(0);
                fs::write(path, serde_json::to_vec(&meta).unwrap()).unwrap();
            }
            "manifest" => fs::write(dir.join("result.json"), b"{").unwrap(),
            _ => (),
        }
        let session = sessions::list(&root).pop().unwrap();
        assert_eq!(session.recovery.is_none(), mode == "complete");
        if mode != "complete" {
            let e = sessions::commit(&mut store, &session.id, Default::default(), 0).unwrap_err();
            assert_eq!(e.code, "E_RECORD");
            assert_eq!(store.revision(), 0);
        }
        match mode {
            "legacy" => assert!(session.warning.contains("Legacy")),
            "timing" => assert!(!session.timing_valid && session.warning.contains("damaged")),
            "manifest" => assert!(session.warning.contains("Damaged final manifest")),
            "missing" => {
                assert_eq!(session.inputs, [2]);
                assert_eq!(session.routes, ["second"]);
            }
            _ => assert_eq!(session.latency, 73),
        }
        sessions::commit(&mut store, &session.id, review(&session), 0).unwrap();
        store.check_assets().unwrap();
        assert_eq!(store.project.tracks.len(), session.inputs.len());
        if mode != "manifest" {
            assert!(store.project.markers.is_empty());
        }
        if mode == "complete" {
            store
                .apply(json!([{"op":"version.name","name":"Take"}]), false)
                .unwrap();
            let mut removed = store.project.clone();
            removed.assets.clear();
            removed.clips.clear();
            removed.contents.clear();
            removed.origins.clear();
            store
                .commit_version(2, removed, json!({"op":"test.remove"}))
                .unwrap();
            let wav = fs::read_dir(root.join("assets"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            fs::remove_file(wav).unwrap();
            let e = store.restore_version("Take", "owner", 3).unwrap_err();
            assert_eq!(e.code, "E_ASSET_MISSING");
            assert_eq!(store.revision(), 3);
            let e = store
                .apply(
                    json!({"author":"owner","ops":[{"op":"history.undo","batch":3}]}),
                    false,
                )
                .unwrap_err();
            assert_eq!(e.code, "E_ASSET_MISSING");
            assert_eq!(store.revision(), 3);
        }
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn damaged_digest_preserves_other_checks_and_empty_take_can_be_archived() {
    let root = super::tests::scratch();
    let mut store = Store::create(&root, Project::default()).unwrap();
    let mut files = disk::Takes::create(&root, "test", 48000, &[0, 1]).unwrap();
    files.append(&[0.125, -0.25]).unwrap();
    files.checkpoint().unwrap();
    files.append(&[0.125, -0.25]).unwrap();
    files.timing(128, 0, None, None, &[]).unwrap();
    let dir = files.finish(None).unwrap();
    let path = dir.join("result.json");
    let mut report: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    report["pcm_blake3"][0] = Value::Null;
    fs::write(&path, serde_json::to_vec(&report).unwrap()).unwrap();
    let session = sessions::list(&root).pop().unwrap();
    assert!(session.warning.contains("Input 1"));
    // Input 1 is covered up to the checkpoint. Input 2 still has a final digest.
    for (input, offset) in [(1, 80), (2, 84)] {
        let wav = dir.join(format!("input-{input:02}.wav"));
        let mut bytes = fs::read(&wav).unwrap();
        bytes[offset] ^= 1;
        fs::write(&wav, &bytes).unwrap();
        let e = sessions::commit(&mut store, &session.id, review(&session), 0).unwrap_err();
        assert_eq!(e.code, "E_VERIFY");
        assert!(e.message.contains(&format!("Input {input}")));
        bytes[offset] ^= 1;
        fs::write(&wav, bytes).unwrap();
    }
    for input in [1, 2] {
        fs::remove_file(dir.join(format!("input-{input:02}.wav"))).unwrap();
    }
    let empty = sessions::list(&root).pop().unwrap();
    assert_eq!(empty.frames, 0);
    assert!(sessions::commit(&mut store, &empty.id, review(&empty), 0).is_err());
    sessions::archive(&root, &empty.id).unwrap();
    assert!(sessions::list(&root).is_empty());
    assert!(
        root.join("recording")
            .join(format!("archived-{}", empty.id))
            .join("result.json")
            .is_file()
    );
    drop(store);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn clip_only_undo_checks_the_retained_library_asset() {
    let root = super::tests::scratch();
    let mut store = Store::create(&root, Project::default()).unwrap();
    let mut files = disk::Takes::create(&root, "test", 48000, &[0]).unwrap();
    for _ in 0..256 {
        files.append(&[0.125]).unwrap();
    }
    files.timing(128, 0, None, None, &[]).unwrap();
    files.finish(None).unwrap();
    let take = sessions::list(&root).pop().unwrap();
    sessions::commit(&mut store, &take.id, Default::default(), 0).unwrap();
    let id = store.project.clips.keys().next().unwrap().clone();
    store
        .apply(json!([{"op":"clip.delete","id":id}]), false)
        .unwrap();
    let key = store.project.assets.keys().next().unwrap().clone();
    let path = root.join(format!("assets/{key}.wav"));
    let wav = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let undo = json!([{"op":"history.undo"}]);
    assert_eq!(
        store.apply(undo.clone(), false).unwrap_err().code,
        "E_ASSET_MISSING"
    );
    assert!(store.project.clips.is_empty());
    assert_eq!(store.revision(), 2);
    fs::write(path, wav).unwrap();
    store.apply(undo, false).unwrap();
    assert!(store.project.clips.contains_key(&id));
    drop(store);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn disposable_recovery_audit() {
    let root = std::env::temp_dir().join(format!(
        "alujo-recovery-audit-{}",
        getrandom::u64().unwrap()
    ));
    fs::create_dir(&root).unwrap();
    let evidence = json!({"journal":journal(&root),"writers":writers(&root),"takes":takes(&root)});
    println!("Recovery audit {evidence}");
    fs::remove_dir_all(&root).unwrap();
}
