//! Disposable portability probes. Report the scope of each verification method.
//! No device, plugin binary, installed model or existing project is required.
use super::*;
use alujo_desktop::recording::sessions;
use alujo_studio::{audio, engine, export};
use alujo_time::Tick;
use std::collections::BTreeMap;

fn files(root: &Path) -> BTreeMap<PathBuf, blake3::Hash> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<PathBuf, blake3::Hash>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            assert!(!path.is_symlink());
            if path.is_dir() {
                walk(&path, root, out);
            } else if path.file_name().unwrap() != ".alujo.lock" {
                out.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    blake3::hash(&fs::read(path).unwrap()),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn copy_closed(source: &Path, dest: &Path) {
    let data = files(source);
    fs::create_dir(dest).unwrap();
    for path in data.keys() {
        let target = dest.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(source.join(path), target).unwrap();
    }
    assert_eq!(files(dest), data);
}

// Build a version 2 take using known bytes. No microphone or system clock.
fn take(root: &Path, n: u8) -> String {
    let id = format!("take-{n:016x}");
    let dir = root.join("recording").join(&id);
    fs::create_dir_all(&dir).unwrap();
    let header = json!({"version":2,"device":"fixture","rate":48000,"inputs":[1]}).to_string();
    let timing = json!({"period":128,"input_latency":0,"routes":[]}).to_string();
    let pcm = (f32::from(n) / 16.).to_le_bytes().repeat(1200);
    let mut wav = vec![];
    audio::take_header(&mut wav, 48000, 1200).unwrap();
    wav.extend(&pcm);
    let result = json!({"frames":1200,"session_blake3":blake3::hash(header.as_bytes()).to_string(),
        "pcm_blake3":[blake3::hash(&pcm).to_string()],
        "timing_blake3":blake3::hash(timing.as_bytes()).to_string(),"error":null});
    for (name, bytes) in [
        ("session.json", header.into_bytes()),
        ("timing.json", timing.into_bytes()),
        ("input-01.wav", wav),
        ("result.json", result.to_string().into_bytes()),
    ] {
        fs::write(dir.join(name), bytes).unwrap();
    }
    id
}

fn plugin_fixture(s: &mut Store) -> (String, String) {
    let state = b"synthetic opaque state";
    let key = blake3::hash(state).to_string();
    let blob = format!("assets/{key}.plugin");
    fs::write(s.root.join(&blob), state).unwrap();
    let mut p = s.project.clone();
    p.master.push("dev_test".into());
    p.devices.insert(
        "dev_test".into(),
        Device {
            kind: "plugin".into(),
            plugin: Some(PluginRef {
                format: "clap".into(),
                id: "fixture".into(),
                name: "Fixture".into(),
                binary: "a".repeat(64),
                state: Some(key),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let key = p.freeze_key();
    let frames = p.tempo_map().unwrap().frame_at(Tick(p.end_tick())).0 as usize;
    let bytes = 0.125f32.to_le_bytes().repeat(frames * 2);
    let pcm = blake3::hash(&bytes).to_string();
    let print = format!("assets/{pcm}.freeze");
    fs::write(s.root.join(&print), bytes).unwrap();
    p.devices.get_mut("dev_test").unwrap().frozen = Some(Freeze { key, pcm });
    p.presets
        .insert("saved".into(), p.devices["dev_test"].clone());
    s.commit_version(s.revision(), p, json!({"op":"fixture.print"}))
        .unwrap();
    (blob, print)
}

fn render(s: &Store) -> Result<String> {
    let mix = engine::render(&s.project, &s.root, false)?;
    Ok(alujo_dsp::pcm_hash(s.project.sample_rate, &mix.master).to_string())
}

fn history_only(parent: &Path) -> Value {
    let root = parent.join("history");
    let mut s = Store::create(&root, Project::default()).unwrap();
    let id = take(&root, 3);
    sessions::commit(&mut s, &id, Default::default(), 0).unwrap();
    let wav = format!("assets/{}.wav", s.project.assets.keys().next().unwrap());
    s.apply(
        json!({"author":"desktop","ops":[{"op":"history.undo"}]}),
        false,
    )
    .unwrap();
    drop(s);
    let dest = parent.join("history-restore");
    copy_closed(&root, &dest);
    fs::remove_file(dest.join(&wav)).unwrap();
    let before = files(&dest);
    let backup_error = Store::verify_backup(&dest).unwrap_err();
    assert_eq!(backup_error.code, "E_ASSET_MISSING");
    assert_eq!(files(&dest), before);
    let mut restored = Store::open(&dest, true).unwrap();
    restored.check_current_assets().unwrap();
    assert_eq!(restored.check_assets().unwrap_err().code, "E_ASSET_MISSING");
    let redo = json!({"author":"desktop","ops":[{"op":"history.redo"}]});
    let error = restored.apply(redo.clone(), false).unwrap_err();
    assert_eq!(error.code, "E_ASSET_MISSING");
    assert_eq!(restored.revision(), 2);
    fs::copy(root.join(&wav), dest.join(&wav)).unwrap();
    let linked = parent.join("before-collect.wav");
    fs::hard_link(dest.join(&wav), &linked).unwrap();
    assert_eq!(restored.collect_assets().unwrap()["assets"], 1);
    fs::write(linked, b"other copy").unwrap();
    restored.check_assets().unwrap();
    restored.apply(redo, false).unwrap();
    restored.check_assets().unwrap();
    drop(restored);
    let repaired = Store::verify_backup(&dest).unwrap();
    assert_eq!(repaired["revision"], 3);
    json!({"current_head_verified":true,"backup_error":backup_error.code,"history_wav_detached":true,"redo_error":error.code,"repaired_revision":repaired["revision"]})
}

fn backup_checks(root: &Path, first: &str, second: &str) -> Value {
    let initial = files(root);
    let checked = Store::verify_backup(root).unwrap();
    assert_eq!(checked["raw_takes"], 2);
    assert_eq!(
        checked["media"],
        json!({"wavs":2,"originals":1,"plugin_states":1,"prints":1})
    );
    assert_eq!(checked["stale_prints"], json!([]));
    assert_eq!(files(root), initial);
    assert!(!root.join(".alujo.lock").exists());
    let mut errors = json!({});
    for name in [
        "ops.jsonl",
        "project.json",
        "input-01.wav",
        "timing.json",
        "session.json",
    ] {
        let path = match name {
            "ops.jsonl" | "project.json" => root.join(name),
            _ => root.join("recording").join(second).join(name),
        };
        let raw = fs::read(&path).unwrap();
        let mut changed = raw.clone();
        match name {
            "ops.jsonl" => changed.extend(b"torn"),
            "project.json" => changed.push(b'!'),
            "session.json" => changed.push(b' '),
            _ => *changed.last_mut().unwrap() ^= 1,
        }
        fs::write(&path, changed).unwrap();
        let before = files(root);
        let error = Store::verify_backup(root).unwrap_err();
        assert_eq!(error.code, "E_VERIFY");
        assert_eq!(files(root), before);
        assert!(!root.join(".alujo.lock").exists());
        errors[name] = json!(error.code);
        fs::write(&path, raw).unwrap();
    }
    let original = root.join("recording").join(first);
    let archived = root.join("recording").join(format!("archived-{first}"));
    let absent = root.join("elsewhere");
    fs::rename(&original, &absent).unwrap();
    assert_eq!(
        Store::verify_backup(root).unwrap_err().code,
        "E_ASSET_MISSING"
    );
    fs::rename(&absent, &archived).unwrap();
    assert_eq!(Store::verify_backup(root).unwrap(), checked);
    fs::rename(archived, original).unwrap();
    assert_eq!(files(root), initial);
    json!({"media":checked["media"],"raw_takes":checked["raw_takes"],"corruption":errors,"read_only":true,"archived_take_verified":true})
}

#[test]
fn portability_and_backup() {
    let parent = std::env::temp_dir().join(fresh("portability"));
    fs::create_dir(&parent).unwrap();
    let root = parent.join("source");
    let mut s = Store::create(&root, Project::default()).unwrap();
    let first = take(&root, 1);
    let second = take(&root, 2);
    sessions::commit(&mut s, &first, Default::default(), 0).unwrap();
    // One unused WAV and one retained original exercise different copy policies.
    let mut p = s.project.clone();
    let used = p.assets.keys().next().unwrap().clone();
    let raw = fs::read(root.join(format!("assets/{used}.wav"))).unwrap();
    let original = format!("originals/{}.wav", blake3::hash(&raw));
    fs::write(root.join(&original), &raw).unwrap();
    p.assets.get_mut(&used).unwrap().original = original.clone();
    formats::stage_pcm(&root, &mut p, "unused".into(), &[[0.2; 2]; 100]).unwrap();
    s.commit_version(1, p, json!({"op":"fixture.library"}))
        .unwrap();
    s.apply(json!([{"op":"version.name","name":"Before print"}]), false)
        .unwrap();
    let (blob, print) = plugin_fixture(&mut s);
    s.checkpoint().unwrap();
    let head = s.project.hash();
    let reference = render(&s).unwrap();
    let snapshot = files(&root);
    let mut stale = s.project.clone();
    stale
        .devices
        .get_mut("dev_test")
        .unwrap()
        .frozen
        .as_mut()
        .unwrap()
        .key = "b".repeat(64);
    let refused = parent.join("stale");
    assert_eq!(
        save(&root, stale, &refused, Kind::Compact)
            .unwrap_err()
            .code,
        "E_VERIFY"
    );
    assert!(!refused.exists());
    for (name, kind) in [
        ("collect", Kind::Collect),
        ("compact", Kind::Compact),
        ("template", Kind::Template),
    ] {
        save(&root, s.project.clone(), &parent.join(name), kind).unwrap();
    }
    verified(
        &root,
        s.project.clone(),
        &parent.join("verified"),
        &export::Settings {
            verified: true,
            ..Default::default()
        },
    )
    .unwrap();
    drop(s);
    assert_eq!(files(&root), snapshot);
    let backup = parent.join("restored");
    copy_closed(&root, &backup);
    fs::rename(&root, parent.join("offline")).unwrap();
    let mut report = json!({"history_only":history_only(&parent),"source_unchanged":true,
        "backup":backup_checks(&backup,&first,&second),"stale_compact_refused":true});
    for name in ["restored", "collect", "compact", "template", "verified"] {
        let dir = parent.join(name);
        let s = Store::open(&dir, true).unwrap();
        s.check_assets().unwrap();
        let audio = if name == "template" {
            Value::Null
        } else {
            match render(&s) {
                Ok(hash) => json!(hash == reference),
                Err(e) => json!(e.code),
            }
        };
        if name != "template" {
            assert_eq!(audio, true);
        }
        let takes = sessions::list(&dir);
        let f = s.project.devices["dev_test"].frozen.as_ref();
        if name == "template" {
            assert!(
                s.project
                    .devices
                    .values()
                    .chain(s.project.presets.values())
                    .all(|d| d.frozen.is_none())
            );
            assert!(
                !files(&dir)
                    .keys()
                    .any(|p| p.extension().is_some_and(|e| e == "freeze"))
            );
            assert!(dir.join(&blob).is_file());
        } else {
            assert_eq!(f.unwrap().key, s.project.freeze_key());
        }
        if dir.join(&print).is_file() {
            assert_eq!(files(&dir)[Path::new(&print)], snapshot[Path::new(&print)]);
        }
        report["copies"][name] = json!({"assets":s.project.assets.len(),"clips":s.project.clips.len(),
            "versions":s.project.versions.len(),"revision":s.revision(),"same_project":s.project.hash()==head,
            "raw_takes":takes.len(),"has_original":dir.join(&original).is_file(),
            "has_state":dir.join(&blob).is_file(),"has_print":dir.join(&print).is_file(),
            "print_current":f.map(|v|v.key==s.project.freeze_key()),"assets_verified":true,
            "same_render":audio});
        if name == "restored" {
            assert_eq!(takes.len(), 2);
            assert_eq!(s.project.hash(), head);
            let mut s = s;
            let base = s.revision();
            sessions::commit(&mut s, &second, Default::default(), base).unwrap();
            s.check_assets().unwrap();
            drop(s);
            assert_eq!(
                Store::verify_backup(&dir).unwrap()["stale_prints"],
                json!(["dev_test"])
            );
            report["unplaced_recovered"] = json!(true);
        }
    }
    let moved = parent.join("Relocated bundle");
    fs::rename(parent.join("verified"), &moved).unwrap();
    export::verify(&moved.join("receipt.json")).unwrap();
    report["receipt_after_move"] = json!(true);
    let collected = parent.join("collect");
    let s = Store::open(&collected, true).unwrap();
    for (kind, path) in [
        ("original", original),
        ("state", blob),
        ("frozen", print),
        ("pcm", format!("assets/{used}.wav")),
    ] {
        let path = collected.join(path);
        let bytes = fs::read(&path).unwrap();
        let mut damaged = bytes.clone();
        *damaged.last_mut().unwrap() ^= 1;
        fs::write(&path, damaged).unwrap();
        let dest = parent.join("damaged-copy");
        let result = save(&collected, s.project.clone(), &dest, Kind::Collect);
        assert!(result.is_err() && !dest.exists());
        assert!(s.check_assets().is_err());
        assert!(Store::verify_backup(&collected).is_err());
        assert!(formats::collect(&collected, &s.project).is_err());
        assert!(s.collect_assets().is_err());
        report["damaged"][kind] = json!({"copy_published":false,"check_assets_passed":false,"backup_passed":false,"collect_in_place_passed":false});
        fs::write(path, bytes).unwrap();
    }
    drop(s);
    assert_eq!(files(&parent.join("offline")), snapshot);
    println!("Portability audit {report}");
    fs::remove_dir_all(parent).unwrap();
}

#[test]
fn historical_device_files_and_origin_only_originals_are_checked() {
    let root = std::env::temp_dir().join(fresh("historical-media"));
    let mut s = Store::create(&root, Project::default()).unwrap();
    let first = take(&root, 4);
    sessions::commit(&mut s, &first, Default::default(), 0).unwrap();
    let (blob, print) = plugin_fixture(&mut s);
    let bytes = b"retained bank definition";
    let original = format!("originals/{}.sfz", blake3::hash(bytes));
    fs::write(root.join(&original), bytes).unwrap();
    let mut p = s.project.clone();
    p.origins.values_mut().next().unwrap()["original"] = json!(original);
    p.devices.clear();
    p.master.clear();
    s.commit_version(s.revision(), p, json!({"op":"fixture.preset_only"}))
        .unwrap();
    let mut p = s.project.clone();
    p.presets.clear();
    p.origins
        .values_mut()
        .next()
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("original");
    s.commit_version(s.revision(), p, json!({"op":"fixture.remove"}))
        .unwrap();
    s.checkpoint().unwrap();
    for file in [&blob, &print, &original] {
        let path = root.join(file);
        let raw = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        s.check_current_assets().unwrap();
        assert_eq!(s.check_assets().unwrap_err().code, "E_ASSET_MISSING");
        assert_eq!(s.collect_assets().unwrap_err().code, "E_ASSET_MISSING");
        assert_eq!(
            Store::verify_backup(&root).unwrap_err().code,
            "E_ASSET_MISSING"
        );
        fs::write(path, raw).unwrap();
    }
    s.check_assets().unwrap();
    drop(s);
    assert_eq!(
        Store::verify_backup(&root).unwrap()["media"],
        json!({"wavs":1,"originals":1,"plugin_states":1,"prints":1})
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn verify_raw_identity_timing_and_stop_status() {
    let root = std::env::temp_dir().join(fresh("raw-take"));
    let mut store = Store::create(&root, Project::default()).unwrap();
    let first = take(&root, 1);
    let second = take(&root, 2);
    sessions::commit(&mut store, &first, Default::default(), 0).unwrap();
    drop(store);
    let dir = root.join("recording");
    let a = dir.join(&first);
    let b = dir.join(&second);
    let saved = Store::verify_backup(&root).unwrap();
    fs::write(dir.join(".DS_Store"), b"metadata").unwrap();
    assert_eq!(Store::verify_backup(&root).unwrap(), saved);
    fs::rename(&a, dir.join("swap")).unwrap();
    fs::rename(&b, &a).unwrap();
    fs::rename(dir.join("swap"), &b).unwrap();
    let changed = Store::verify_backup(&root).unwrap();
    assert_ne!(saved["recordings_hash"], changed["recordings_hash"]);
    assert_eq!(saved["journal_checksum"], changed["journal_checksum"]);
    let stop = a.join("result.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&stop).unwrap()).unwrap();
    let verify_bad = || assert_eq!(Store::verify_backup(&root).unwrap_err().code, "E_VERIFY");
    fs::write(&stop, b"{").unwrap();
    verify_bad();
    manifest["error"] = json!("driver stopped");
    fs::write(&stop, manifest.to_string()).unwrap();
    assert_eq!(
        Store::verify_backup(&root).unwrap()["stopped_takes"],
        json!([first])
    );
    let timing = a.join("timing.json");
    let bad = json!({"period":128,"input_latency":u64::MAX,"routes":[]}).to_string();
    fs::write(&timing, &bad).unwrap();
    manifest["timing_blake3"] = json!(blake3::hash(bad.as_bytes()).to_string());
    fs::write(&stop, manifest.to_string()).unwrap();
    verify_bad();
    fs::remove_file(&timing).unwrap();
    manifest["timing_blake3"] = Value::Null;
    fs::write(&stop, manifest.to_string()).unwrap();
    verify_bad();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn reject_self_consistent_but_unrenderable_prints() {
    let parent = std::env::temp_dir().join(fresh("invalid-print"));
    let root = parent.join("song");
    let mut s = Store::create(&root, Project::default()).unwrap();
    let id = take(&root, 1);
    sessions::commit(&mut s, &id, Default::default(), 0).unwrap();
    let (_, print) = plugin_fixture(&mut s);
    let mut nonfinite = fs::read(root.join(print)).unwrap();
    nonfinite[..4].copy_from_slice(&f32::NAN.to_le_bytes());
    for bytes in [vec![0; 8], nonfinite] {
        let key = blake3::hash(&bytes).to_string();
        fs::write(root.join(format!("assets/{key}.freeze")), bytes).unwrap();
        let mut p = s.project.clone();
        p.devices
            .get_mut("dev_test")
            .unwrap()
            .frozen
            .as_mut()
            .unwrap()
            .pcm = key;
        let dest = parent.join("compact");
        assert!(save(&root, p.clone(), &dest, Kind::Compact).is_err());
        assert!(!dest.exists());
        s.commit_version(s.revision(), p, json!({"op":"fixture.replace_print"}))
            .unwrap();
        s.checkpoint().unwrap();
        assert_eq!(Store::verify_backup(&root).unwrap_err().code, "E_VERIFY");
    }
    drop(s);
    fs::remove_dir_all(parent).unwrap();
}
