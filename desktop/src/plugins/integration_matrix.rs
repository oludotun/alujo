//! Optional supplemental project path. Unlike the raw repeatability probe,
//! reopening here sends the project's committed overrides and automation.
use super::*;
use alujo_studio::store::Store;
use serde_json::{Value, json};
use std::io::Write;

fn trial(
    root: &Path,
    e: &Entry,
    info: &Descriptor,
    row: &mut Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut s = Store::create(root, Project::default())?;
    let mut device = repeat::device(e, info);
    let first = info
        .params
        .iter()
        .find(|p| p.max > p.min && p.step == 0. && p.programs.is_empty());
    if let Some(p) = first {
        let v = p.min + (p.max - p.min) * 0.375;
        device.params.insert(p.id.to_string(), v);
        row["parameter"] = json!(p.name);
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
    if restored.plugin.as_ref().unwrap().state != key {
        return Err("state differs".into());
    }
    row["opaque"] = json!(key.is_some());
    row["stage"] = json!("reprint");
    let replay = render(&s.project)?;
    row["pcm"] = json!(alujo_dsp::pcm_hash(48000, &reference).to_string());
    row["stage"] = json!(if replay != reference {
        "different"
    } else if !reference.iter().flatten().any(|v| v.abs() > 1e-7) {
        "silent"
    } else {
        "matched"
    });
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
