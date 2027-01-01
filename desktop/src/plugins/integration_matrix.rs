//! Optional supplemental project path. Unlike the raw repeatability probe,
//! reopening here sends the project's committed overrides and automation.
use super::*;
use alujo_studio::store::Store;
use serde_json::{Value, json};
use std::io::Write;

fn first_output(pcm: &[Stereo]) -> Option<usize> {
    pcm.iter()
        .position(|frame| frame.iter().any(|v| v.abs() > 1e-7))
}

// A separate stimulus for delayed effects. Reuse the committed state and
// static overrides, with no project automation or tempo supplied by the host.
fn impulse(root: &Path, e: &Entry, device: &Device) -> io::Result<Vec<Stereo>> {
    let db = Catalog::from([(e.path.clone(), e.clone())]);
    let (mut host, mut events, _) = open(&db, root, 48000, device, 512, Mode::Direct)?;
    let mut input = [0.; 1024];
    input[0] = 0.5;
    input[512] = 0.5;
    let mut pcm = Vec::with_capacity(192000);
    let until = Instant::now() + Duration::from_secs(30);
    for first in (0..192000).step_by(512) {
        let mut out = [0.; 1024];
        let status = host.process(
            &input,
            &events,
            &mut out,
            until.min(Instant::now() + TIMEOUT),
        )?;
        if status != Status::Processed || !out.iter().all(|x| x.is_finite()) {
            return Err(io::Error::other(format!(
                "Invalid impulse output at {first}, status {status:?}"
            )));
        }
        pcm.extend((0..512).map(|i| [out[i], out[512 + i]]));
        input.fill(0.);
        events.clear();
    }
    host.close()?;
    Ok(pcm)
}

fn delayed_output(root: &Path, e: &Entry, device: &Device) -> io::Result<Value> {
    let a = impulse(root, e, device)?;
    let b = impulse(root, e, device)?;
    Ok(json!({"frames":a.len(),"rate":48000,"equal":a==b,
        "first_output":[first_output(&a),first_output(&b)],
        "pcm":[alujo_dsp::pcm_hash(48000,&a).to_string(),alujo_dsp::pcm_hash(48000,&b).to_string()]}))
}

#[test]
fn first_output_includes_delays_and_both_channels() {
    let mut pcm = vec![[1e-7, 0.]; 96001];
    assert_eq!(first_output(&pcm), None);
    pcm[96000][1] = -0.25;
    assert_eq!(first_output(&pcm), Some(96000));
}

fn trial(
    root: &Path,
    e: &Entry,
    info: &Descriptor,
    row: &mut Value,
) -> Result<(), Box<dyn std::error::Error>> {
    row["stage"] = json!("create");
    let mut s = Store::create(root, Project::default())?;
    let mut device = repeat::device(e, info);
    let first = repeat::continuous(&info.params);
    if let Some(p) = first {
        let v = p.min + (p.max - p.min) * 0.375;
        device.params.insert(p.id.to_string(), v);
        row["parameter"] = json!(p.name);
        row["parameter_id"] = json!(p.id);
        row["initial"] = json!(v);
    }
    row["stage"] = json!("edit");
    let d = checkpoint(root, 48000, device)?;
    let key = d.plugin.as_ref().unwrap().state.clone();
    let mut ops = vec![
        json!({"op":"track.create","id":"trk_test"}),
        json!({"op":"device.insert","track":if info.instrument {"trk_test"} else {"master"},"id":"dev_test","value":d}),
        json!({"op":"content.create","id":"cnt_test"}),
        json!({"op":"notes.add","id":"cnt_test","notes":[{"key":60,"at":96,"length":23040}]}),
        json!({"op":"clip.create","id":"clp_test","value":{"track":"trk_test","content":"cnt_test","length":30720}}),
    ];
    if !info.instrument {
        ops.push(json!({"op":"device.insert","track":"trk_test","id":"dev_source","value":{"kind":"synth"}}));
    }
    if let Some(p) = first {
        let v = p.min + (p.max - p.min) * 0.625;
        row["automated"] = json!(v);
        ops.push(json!({"op":"param.automate","id":"lan_test","value":{"target":"dev_test","param":p.id.to_string(),"points":[
          {"at":0,"value":d.params[&p.id.to_string()]},{"at":15360,"value":v}]}}));
    }
    row["stage"] = json!("commit");
    s.apply(json!(ops), false)?;
    let project = s.project.hash();
    let render = |p: &Project| -> Result<_, Box<dyn std::error::Error>> {
        let frozen = freeze_all(root, p)?;
        let pcm = engine::render(&frozen, root, false)?.master;
        if pcm.len() != 48000 || pcm.iter().flatten().any(|v| !v.is_finite()) {
            return Err("invalid audio".into());
        }
        Ok(pcm)
    };
    row["stage"] = json!("print");
    let reference = render(&s.project)?;
    row["pcm"] = json!(alujo_dsp::pcm_hash(48000, &reference).to_string());
    drop(s);
    row["stage"] = json!("reopen");
    let s = Store::open(root, true)?;
    s.check_assets()?;
    if project != s.project.hash() {
        return Err("project changed".into());
    }
    let reopened = &s.project.devices["dev_test"];
    row["stage"] = json!("recall");
    let restored = checkpoint(root, 48000, reopened.clone())?;
    row["saved_state"] = json!(key);
    row["recalled_state"] = json!(restored.plugin.as_ref().unwrap().state);
    if restored.plugin.as_ref().unwrap().state != key {
        return Err("state differs".into());
    }
    row["opaque"] = json!(key.is_some());
    row["stage"] = json!("reprint");
    let replay = render(&s.project)?;
    row["first_output"] = json!([first_output(&reference), first_output(&replay)]);
    row["replay_pcm"] = json!(alujo_dsp::pcm_hash(48000, &replay).to_string());
    row["stage"] = json!(if replay != reference {
        "different"
    } else if first_output(&reference).is_none() {
        "silent"
    } else {
        "matched"
    });
    if row["stage"] == "silent" && !info.instrument {
        row["impulse"] = delayed_output(root, e, reopened)
            .unwrap_or_else(|err| json!({"error":err.to_string()}));
    }
    Ok(())
}

#[test]
#[ignore = "unattended diagnostic on an explicitly trusted plugin folder"]
fn recall_matrix() {
    let (home, trusted) = super::integration::sandbox();
    let mut files = vec![];
    discover(&trusted, 0, &mut files).unwrap();
    files.sort();
    assert!(!files.is_empty());
    let mut db = Catalog::new();
    let mut report = fs::File::create_new(home.join("recall.jsonl")).unwrap();
    let mut index = 0;
    for file in files {
        let entry = scan(&file, &mut db, true).unwrap();
        let mut row =
            json!({"file":file.file_name().unwrap().to_string_lossy(),"binary":entry.hash});
        if let Some(error) = &entry.blocked {
            row["stage"] = json!("blocked");
            row["error"] = json!(error);
            writeln!(report, "{row}").unwrap();
        }
        for info in &entry.effects {
            index += 1;
            let mut row = row.clone();
            row["name"] = json!(info.name);
            row["id"] = json!(info.id);
            if let Err(err) = trial(
                &home.join(format!("project-{index}")),
                &entry,
                info,
                &mut row,
            ) {
                row["error"] = json!(err.to_string());
            }
            writeln!(report, "{row}").unwrap();
        }
    }
    println!("Collected {index} class results. Inspect recall.jsonl for individual failures.");
}
