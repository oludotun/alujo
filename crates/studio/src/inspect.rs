use crate::{Error, Result, engine, formats, model::*, store::Store};
use serde_json::{Value, json};

pub fn overview(s: &Store) -> Value {
    let p = &s.project;
    let mut order: Vec<_> = p.tracks.iter().collect();
    order.sort_by_key(|(_, t)| &t.order);
    let mut sections: Vec<_> = p.sections.values().collect();
    sections.sort_by_key(|v| v.at);
    let short = |v: &str, n| v.chars().take(n).collect::<String>();
    let form: Vec<_> = sections
        .iter()
        .take(16)
        .map(|s| json!([short(&s.name, 16), s.at, s.length]))
        .collect();
    let rows: Vec<_> = order
        .into_iter()
        .take(30)
        .map(|(id, t)| {
            let chain = t
                .chain
                .iter()
                .filter_map(|d| p.devices.get(d))
                .map(|d| d.preset.as_ref().unwrap_or(&d.kind).as_str())
                .collect::<Vec<_>>()
                .join(">");
            let map: String = sections
                .iter()
                .take(16)
                .map(|s| {
                    if p.clips.values().any(|c| {
                        c.track == *id
                            && !c.mute
                            && c.at < s.at + s.length
                            && c.at + c.length > s.at
                    }) {
                        '+'
                    } else {
                        '-'
                    }
                })
                .collect();
            format!(
                "{id} {} {} {} {}dB{}",
                short(if t.role.is_empty() { &t.name } else { &t.role }, 12),
                map,
                short(&chain, 24),
                t.gain_db,
                if t.mute { " mute" } else { "" }
            )
        })
        .collect();
    let mut summary = json!({"revision":s.revision(),"name":short(&p.name,64),"rate":p.sample_rate,"length_ticks":p.end_tick(),
        "tempo":p.tempo.iter().take(8).collect::<Vec<_>>(),"key":p.keys.first(),"form":form,
        "tracks":rows,"total_tracks":p.tracks.len(),"warnings":s.warnings});
    if !p.pins.is_empty() {
        let open = p.pins.iter().filter(|(_, pin)| !pin.resolved);
        summary["open_comments"] = json!(open.clone().count());
        summary["comments"] = json!(
            open.take(6)
                .map(|(id, pin)| {
                    let location = crate::comments::locate(p, pin);
                    json!({"id":id,"text":short(&pin.text,96),"location":location})
                })
                .collect::<Vec<_>>()
        );
    }
    summary
}

mod timeline;

pub fn query(p: &Project, args: &Value) -> Result<Value> {
    let select = args
        .as_str()
        .or_else(|| args["select"].as_str())
        .unwrap_or("tracks");
    let filter = args["where"].as_object();
    let fields = args["fields"].as_array();
    let cursor = args["cursor"].as_u64().unwrap_or(0) as usize;
    let limit = args["limit"].as_u64().unwrap_or(100).clamp(1, 1000) as usize;
    if matches!(select, "timeline_notes" | "lane_points") {
        return timeline::page(p, select, args, cursor, limit);
    }
    let mut rows = vec![];
    if matches!(select, "comments" | "pins") {
        rows.extend(p.pins.iter().map(|(id, pin)| {
            let mut row = crate::comments::row(p, id, pin);
            row["at"] = row["location"]["tick"].clone();
            row["track"] = row["location"]["track"].clone();
            row["kind"] = row["target"]["kind"].clone();
            row
        }));
        if select == "comments" {
            rows.extend(
                p.comments
                    .iter()
                    .map(|(id, text)| json!({"id":id,"value":text})),
            );
        }
    } else if select == "notes" {
        for (id, content) in &p.contents {
            for (key, n) in &content.notes {
                let mut row = json!(n);
                row["id"] = json!(key);
                row["content"] = json!(id);
                rows.push(row);
            }
        }
    } else {
        let doc = json!(p);
        let value = doc
            .get(select)
            .ok_or_else(|| Error::new("E_SCHEMA", "select", "Unknown project collection"))?;
        match value {
            Value::Object(items) => {
                for (key, v) in items {
                    if v.is_object() {
                        let mut row = v.clone();
                        row["id"] = json!(key);
                        rows.push(row);
                    } else {
                        rows.push(json!({"id":key,"value":v}));
                    }
                }
            }
            Value::Array(items) => rows.clone_from(items),
            _ => return Ok(value.clone()),
        }
    }
    rows.retain(|r| {
        if let Some(f) = filter
            && f.iter().any(|(k, v)| r.get(k) != Some(v))
        {
            return false;
        }
        if let (Some(start), Some(end), Some(at)) = (
            args["range"][0].as_i64(),
            args["range"][1].as_i64(),
            r["at"].as_i64(),
        ) {
            return at < end && at.saturating_add(r["length"].as_i64().unwrap_or(1)) > start;
        }
        true
    });
    let total = rows.len();
    let mut rows: Vec<_> = rows.into_iter().skip(cursor).take(limit).collect();
    if select == "notes"
        && fields.is_none()
        && args["format"] != "json"
        && !rows.is_empty()
        && rows.iter().all(|r| r["content"] == rows[0]["content"])
    {
        let content = &rows[0]["content"];
        let notes: Vec<_> = rows
            .iter()
            .map(|v| p.contents[content.as_str().unwrap()].notes[v["id"].as_str().unwrap()].clone())
            .collect();
        let bar = p.bar_ticks(0);
        let end = notes.iter().map(|n| n.at + n.length).max().unwrap_or(0);
        if let Some(text) = formats::print_notes(&notes, bar, ((end + bar - 1) / bar) as usize) {
            return Ok(
                json!({"content":content,"text":text,"total":total,"cursor":(cursor+rows.len()<total).then_some(cursor+rows.len())}),
            );
        }
    }
    if let Some(keys) = fields {
        for r in &mut rows {
            if let Some(m) = r.as_object_mut() {
                m.retain(|k, _| keys.iter().any(|v| v == k));
            }
        }
    }
    Ok(
        json!({"total":total,"cursor":(cursor.saturating_add(limit)<total).then(||cursor+limit),"items":rows}),
    )
}

pub fn library(p: &Project, search: &str) -> Value {
    let q = search.to_lowercase();
    let mut found = vec![];
    for (k, v) in [("synth", engine::presets()), ("drums", engine::kits())] {
        for name in v {
            if format!("{k} {name}").contains(&q) {
                found.push(json!({"kind":k,"name":name}));
            }
        }
    }
    for (id, d) in &p.presets {
        if format!("{} {id}", d.kind).to_lowercase().contains(&q) {
            found.push(json!({"kind":d.kind,"name":id}));
        }
    }
    for (id, a) in &p.assets {
        if a.name.to_lowercase().contains(&q)
            || a.tags.iter().any(|v| v.to_lowercase().contains(&q))
        {
            found.push(json!({"kind":"sample","name":a.name,"asset":id,"tags":a.tags}));
        }
        if found.len() >= 100 {
            break;
        }
    }
    json!(found)
}

pub use alujo_analysis::notes::{notes, report as harmony};
