//! Versioned edits. A batch gets a private JSON view until its final reference check.
pub mod arrangement;
mod pattern;
use crate::{Error, Result, formats::parse_notes, model::*};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Change {
    pub path: Vec<String>,
    pub before: Value,
    pub after: Value,
    pub existed: bool,
    pub exists: bool,
}
impl Change {
    pub fn reverse(&self) -> Self {
        Self {
            path: self.path.clone(),
            before: self.after.clone(),
            after: self.before.clone(),
            existed: self.exists,
            exists: self.existed,
        }
    }
    pub fn overlaps(&self, other: &Self) -> bool {
        // Structural splices invalidate following indexes. Treat them
        // conservatively as touching the array for concurrent edits.
        fn scope(path: &[String]) -> &[String] {
            if path.last().is_some_and(|k| k.starts_with("@splice:")) {
                &path[..path.len() - 1]
            } else {
                path
            }
        }
        let (a, b) = (scope(&self.path), scope(&other.path));
        a.starts_with(b) || b.starts_with(a)
    }
    pub fn apply(&self, doc: &mut Value) -> Result<()> {
        let (key, parents) = self
            .path
            .split_last()
            .ok_or_else(|| Error::new("E_SCHEMA", "patch", "Empty path"))?;
        let path = self.path.join(".");
        let mut node = doc;
        for p in parents {
            node = if let Value::Array(list) = node {
                p.parse::<usize>().ok().and_then(|i| list.get_mut(i))
            } else {
                node.get_mut(p)
            }
            .ok_or_else(|| Error::new("E_CONFLICT", &path, "Missing parent"))?;
        }
        if let Value::Array(list) = node {
            let changed = || Error::new("E_CONFLICT", &path, "List entry changed since edit");
            if let Some(index) = key.strip_prefix("@splice:") {
                let at = index.parse::<usize>().map_err(|_| changed())?;
                let old = self.before.as_array().ok_or_else(changed)?;
                let new = self.after.as_array().ok_or_else(changed)?;
                let end = at.checked_add(old.len()).ok_or_else(changed)?;
                if list.get(at..end) != Some(old.as_slice()) {
                    return Err(changed());
                }
                list.splice(at..end, new.iter().cloned());
            } else {
                let dest = list
                    .get_mut(key.parse::<usize>().map_err(|_| changed())?)
                    .ok_or_else(changed)?;
                if !self.existed || !self.exists || dest != &self.before {
                    return Err(changed());
                }
                *dest = self.after.clone();
            }
            return Ok(());
        }
        let map = node
            .as_object_mut()
            .ok_or_else(|| Error::new("E_SCHEMA", &path, "Expected map"))?;
        if map.get(key) != self.existed.then_some(&self.before) {
            return Err(Error::new("E_CONFLICT", &path, "Value changed since edit"));
        }
        if self.exists {
            map.insert(key.clone(), self.after.clone());
        } else {
            map.remove(key);
        }
        Ok(())
    }
}
pub fn diff(a: &Value, b: &Value) -> Vec<Change> {
    changes(a, b, true)
}
/// Revision zero is a full snapshot. Its original representation is part
/// of receipts for projects regenerated from a seed, including the log seal.
pub fn initial_diff(a: &Value, b: &Value) -> Vec<Change> {
    changes(a, b, false)
}
fn changes(a: &Value, b: &Value, compact: bool) -> Vec<Change> {
    fn walk(
        a: Option<&Value>,
        b: Option<&Value>,
        path: &mut Vec<String>,
        out: &mut Vec<Change>,
        compact: bool,
    ) {
        if a == b {
            return;
        }
        if let (Some(Value::Object(x)), Some(Value::Object(y))) = (a, b) {
            for k in x.keys().chain(y.keys()).collect::<BTreeSet<_>>() {
                path.push(k.clone());
                walk(x.get(k), y.get(k), path, out, compact);
                path.pop();
            }
        } else if compact && let (Some(Value::Array(x)), Some(Value::Array(y))) = (a, b) {
            if x.len() == y.len() {
                for (i, (old, new)) in x.iter().zip(y).enumerate().filter(|(_, (a, b))| a != b) {
                    path.push(i.to_string());
                    walk(Some(old), Some(new), path, out, compact);
                    path.pop();
                }
            } else {
                let prefix = x.iter().zip(y).take_while(|(a, b)| a == b).count();
                let suffix = x[prefix..]
                    .iter()
                    .rev()
                    .zip(y[prefix..].iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count();
                path.push(format!("@splice:{prefix}"));
                out.push(Change {
                    path: path.clone(),
                    before: json!(&x[prefix..x.len() - suffix]),
                    after: json!(&y[prefix..y.len() - suffix]),
                    existed: true,
                    exists: true,
                });
                path.pop();
            }
        } else {
            out.push(Change {
                path: path.clone(),
                before: a.cloned().unwrap_or_default(),
                after: b.cloned().unwrap_or_default(),
                existed: a.is_some(),
                exists: b.is_some(),
            });
        }
    }
    let mut out = vec![];
    walk(Some(a), Some(b), &mut vec![], &mut out, compact);
    out
}
pub fn bad(path: &str, msg: &str) -> Error {
    Error::new("E_SCHEMA", path, msg)
}
fn text<'a>(o: &'a Value, key: &str) -> Result<&'a str> {
    o[key]
        .as_str()
        .filter(|x| !x.is_empty())
        .ok_or_else(|| bad(key, "Expected nonempty string"))
}
fn unique(map: &Value, id: &str) -> Result<()> {
    if map.get(id).is_some() {
        Err(Error::new("E_DUPLICATE_ID", "id", id))
    } else {
        Ok(())
    }
}
fn existing<'a>(doc: &'a Value, k: &str, id: &str) -> Result<&'a Value> {
    doc[k]
        .get(id)
        .ok_or_else(|| Error::new("E_UNKNOWN_ID", k, id))
}
fn merge(node: &mut Value, patch: &Value) -> Result<()> {
    let m = patch
        .as_object()
        .ok_or_else(|| bad("value", "Expected field map"))?;
    for (k, v) in m {
        node[k] = v.clone();
    }
    Ok(())
}
// Derived frame coordinates no longer describe an explicitly re-trimmed
// clip. Apply this rule equally to overrides on split and duplicate.
fn merge_record(kind: &str, obj: &mut Value, patch: &Value) -> Result<()> {
    if kind == "clip" {
        let changed = |field: &str| patch.get(field).is_some_and(|v| v != &obj[field]);
        let trim = changed("offset") || changed("loop_ticks");
        let envelope = changed("fade_in")
            || changed("fade_out")
            || changed("length")
            || patch.get("audio").is_some_and(|v| {
                v["line"] != obj["audio"]["line"] || v["fade_trim"] != obj["audio"]["fade_trim"]
            });
        if trim {
            obj.as_object_mut().unwrap().remove("elapsed_frames");
        }
        if envelope {
            obj.as_object_mut().unwrap().remove("envelope_frames");
        }
    }
    merge(obj, patch)
}
fn remove(doc: &mut Value, k: &str, id: &str) {
    if let Some(m) = doc[k].as_object_mut() {
        m.remove(id);
    }
}
fn chain<'a>(doc: &'a mut Value, track: &str) -> Result<&'a mut Vec<Value>> {
    let v = if track == "master" {
        &mut doc["master"]
    } else {
        existing(doc, "tracks", track)?;
        &mut doc["tracks"][track]["chain"]
    };
    v.as_array_mut()
        .ok_or_else(|| bad("chain", "Expected device IDs"))
}
fn typed<T: serde::de::DeserializeOwned + Serialize>(v: &Value) -> Result<Value> {
    Ok(serde_json::to_value(serde_json::from_value::<T>(
        v.clone(),
    )?)?)
}
fn family(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "comment" => ("pins", "cmt"),
        "section" => ("sections", "sec"),
        "track" => ("tracks", "trk"),
        "marker" => ("markers", "mrk"),
        "content" => ("contents", "cnt"),
        "clip" => ("clips", "clp"),
        "device" => ("devices", "dev"),
        "send" => ("sends", "snd"),
        "asset" => ("assets", "ast"),
        "param" | "automation" => ("lanes", "lan"),
        "notes" => ("contents", "cnt"),
        _ => return None,
    })
}
fn entity(f: &str, v: &Value) -> Result<Value> {
    match f {
        "track" => typed::<Track>(v),
        "clip" => typed::<Clip>(v),
        "section" => typed::<Section>(v),
        "marker" => typed::<Marker>(v),
        "content" => typed::<Content>(v),
        "send" => typed::<Send>(v),
        "device" => typed::<Device>(v),
        "asset" => typed::<Asset>(v),
        _ => Err(bad("op", "Invalid entity")),
    }
}

pub use crate::schema::{OPS, describe};

// Check operation envelopes from the same catalogue exposed through CLI/MCP.
// Nested entities deserialize with deny_unknown_fields, then model validation
// checks ranges, references and cross-entity invariants on the final batch.
pub fn envelope(o: &Value) -> Result<()> {
    use std::sync::{LazyLock, OnceLock};
    // A cold fader move should not have to build every other operation's
    // schema. Only registered names can reserve a slot in the cache.
    static SCHEMAS: LazyLock<Map<OnceLock<Value>>> = LazyLock::new(|| {
        OPS.iter()
            .map(|&k| (k.to_owned(), OnceLock::new()))
            .collect()
    });
    let name = text(o, "op")?;
    let schema = SCHEMAS
        .get(name)
        .ok_or_else(|| bad("op", "Unknown operation"))?
        .get_or_init(|| describe(Some(name)).expect("registered schema"));
    for key in schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
    {
        if o.get(key).is_none() {
            return Err(bad(key, "Missing required field"));
        }
    }
    for (key, v) in o.as_object().unwrap() {
        let field = schema["properties"]
            .get(key)
            .ok_or_else(|| bad(key, "Unknown operation field"))?;
        let valid = match field["type"].as_str() {
            Some("string") => v.as_str().is_some_and(|s| !s.is_empty()),
            Some("integer") => v.is_i64(),
            Some("number") => v.is_number(),
            Some("boolean") => v.is_boolean(),
            Some("array") => v.is_array(),
            Some("object") => v.is_object(),
            _ => true,
        };
        if !valid || field.get("const").is_some_and(|c| c != v) {
            return Err(bad(key, "Wrong type or unsupported value"));
        }
        if let Some(n) = v.as_i64()
            && (field["minimum"].as_i64().is_some_and(|m| n < m)
                || field["maximum"].as_i64().is_some_and(|m| n > m)
                || matches!(key.as_str(), "batch" | "index") && n < 0)
        {
            return Err(bad(key, "Outside allowed range"));
        }
    }
    Ok(())
}

fn detached(doc: &mut Value, id: &str) {
    for t in doc["tracks"].as_object_mut().unwrap().values_mut() {
        if let Some(c) = t["chain"].as_array_mut() {
            c.retain(|x| x != id);
        }
    }
    doc["master"].as_array_mut().unwrap().retain(|x| x != id);
}
fn drop_lanes(doc: &mut Value, id: &str) {
    doc["lanes"]
        .as_object_mut()
        .unwrap()
        .retain(|_, v| v["target"] != id);
}
fn delete_track(doc: &mut Value, id: &str, cascade: bool) -> Result<()> {
    let track = existing(doc, "tracks", id)?.clone();
    for dev in track["chain"]
        .as_array()
        .ok_or_else(|| bad("chain", "Invalid chain"))?
    {
        let d = dev
            .as_str()
            .ok_or_else(|| bad("chain", "Invalid device ID"))?;
        drop_lanes(doc, d);
        remove(doc, "devices", d);
    }
    drop_lanes(doc, id);
    doc["clips"]
        .as_object_mut()
        .unwrap()
        .retain(|_, c| c["track"] != id);
    if !cascade
        && (doc["sends"]
            .as_object()
            .unwrap()
            .values()
            .any(|s| s["from"] == id || s["to"] == id)
            || doc["tracks"]
                .as_object()
                .unwrap()
                .values()
                .any(|t| t["output"] == id || t["parent"] == id)
            || doc["devices"].as_object().unwrap().values().any(|d| {
                d["sidechain"] == id
                    || d["regions"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|r| r["bus"] == id))
            }))
    {
        return Err(Error::new(
            "E_IN_USE",
            "id",
            "Track is referenced by routing. Remove the route or use cascade.",
        ));
    }
    if cascade {
        doc["sends"]
            .as_object_mut()
            .unwrap()
            .retain(|_, s| s["from"] != id && s["to"] != id);
        for t in doc["tracks"].as_object_mut().unwrap().values_mut() {
            if t["output"] == id {
                t["output"] = json!("master");
            }
            if t["parent"] == id {
                t["parent"] = Value::Null;
            }
        }
        for d in doc["devices"].as_object_mut().unwrap().values_mut() {
            if d["sidechain"] == id {
                d["sidechain"] = Value::Null;
            }
            if let Some(regions) = d["regions"].as_array_mut() {
                for region in regions.iter_mut().filter(|r| r["bus"] == id) {
                    region["bus"] = Value::Null;
                }
            }
        }
    }
    remove(doc, "tracks", id);
    Ok(())
}

pub fn edit(project: &Project, ops: &mut [Value], revision: u64) -> Result<Project> {
    let doc = apply_ops(project, serde_json::to_value(project)?, ops, revision)?;
    let after: Project = serde_json::from_value(doc)?;
    after.validate()?;
    Ok(after)
}

/// Current-head edits that read and write a single record can use the same
/// dispatcher on just that record. Pins may follow an edit across records,
/// and text notation reads the meter map, so both use the full document.
pub fn edit_with_diff(
    project: &Project,
    ops: &mut [Value],
    revision: u64,
) -> Result<(Project, Vec<Change>)> {
    if project.pins.is_empty()
        && let [op] = ops
    {
        let id = op["id"].as_str().unwrap_or_default().to_owned();
        let record = match op["op"].as_str() {
            Some("track.update") => project
                .tracks
                .get(&id)
                .map(|t| json!({"tracks":{(id.clone()):t}})),
            Some("notes.add") if op.get("text").is_none() => project
                .contents
                .get(&id)
                .map(|c| json!({"contents":{(id.clone()):c}})),
            _ => None,
        };
        if let Some(before) = record {
            let mut doc = apply_ops(project, before.clone(), ops, revision)?;
            // Both handlers write the canonical typed record back into doc.
            let changes = diff(&before, &doc);
            let mut after = project.clone();
            if let Some(tracks) = doc.get_mut("tracks") {
                after
                    .tracks
                    .insert(id.clone(), serde_json::from_value(tracks[&id].take())?);
            } else {
                after.contents.insert(
                    id.clone(),
                    serde_json::from_value(doc["contents"][&id].take())?,
                );
            }
            after.validate()?;
            return Ok((after, changes));
        }
    }
    let after = edit(project, ops, revision)?;
    let changes = diff(&json!(project), &json!(after));
    Ok((after, changes))
}

fn apply_ops(project: &Project, mut doc: Value, ops: &mut [Value], revision: u64) -> Result<Value> {
    if ops.is_empty() || ops.len() > 10000 {
        return Err(bad("ops", "Use 1–10000 operations"));
    }
    let standalone = ops.len() == 1;
    let mut trim_clock = None;
    for (i, o) in ops.iter_mut().enumerate() {
        let res = (|| -> Result<()> {
            let name = text(o, "op")?.to_owned();
            envelope(o)?;
            o["version"] = json!(1);
            let (f, verb) = name.split_once('.').unwrap();
            let (map, prefix) = family(f).unwrap_or(("", ""));
            let new_id = |pre: &str, slot: usize| {
                let h =
                    blake3::hash(format!("{}:main:{revision}:{i}:{slot}", project.id).as_bytes())
                        .to_hex();
                format!("{pre}_{}", &h[..16])
            };
            let create = matches!(verb, "create" | "insert" | "automate" | "register");
            if create && o.get("id").is_none() {
                o["id"] = new_id(prefix, 0).into();
            }
            let id = o["id"].as_str().unwrap_or("").to_owned();
            let k = id.as_str();
            let v = o.get("value").cloned().unwrap_or(json!({}));
            if create {
                unique(&doc[map], k)?;
            }
            match name.as_str() {
                _ if f == "comment" => crate::comments::apply(&mut doc, o)?,
                "arrangement.move" | "arrangement.duplicate" => {
                    if !standalone {
                        return Err(bad("ops", "Use an arrangement operation by itself"));
                    }
                    let section = project
                        .sections
                        .get(k)
                        .ok_or_else(|| Error::new("E_UNKNOWN_ID", "id", k))?;
                    let tempo = o["fixed_tempo"] != true;
                    let dst = if verb == "move" {
                        let bar = o["bar"]
                            .as_i64()
                            .filter(|v| (1..=1_000_000).contains(v))
                            .ok_or_else(|| bad("bar", "Use a one-based bar up to 1000000"))?;
                        Some(arrangement::destination(project, section, bar, tempo))
                    } else {
                        None
                    };
                    let mut slot = 0;
                    let mut edits = arrangement::section(project, k, dst, tempo, |pre| {
                        slot += 1;
                        new_id(pre, slot)
                    });
                    if edits.is_empty() {
                        return Err(bad("bar", "Section already at this position"));
                    }
                    doc = apply_ops(project, doc.take(), &mut edits, revision)?;
                }
                "pattern.place" => pattern::place(&mut doc, o, new_id)?,
                "project.set" => {
                    for field in v
                        .as_object()
                        .ok_or_else(|| bad("value", "Expected fields"))?
                        .keys()
                    {
                        if !matches!(field.as_str(), "name" | "length" | "seed" | "pan_law") {
                            return Err(bad(field, "Unsupported project field"));
                        }
                    }
                    merge(&mut doc, &v)?;
                }
                "tempo.write" | "meter.write" | "key.write" | "chord.write" => {
                    let key = match f {
                        "key" => "keys",
                        "chord" => "chords",
                        x => x,
                    };
                    if key == "tempo" {
                        trim_clock = None;
                    }
                    doc[key] = v;
                }
                "version.name" => doc["versions"][text(o, "name")?] = revision.into(),
                "track.delete" => delete_track(&mut doc, k, o["cascade"] == true)?,
                "device.insert" | "device.move" => {
                    if create {
                        doc[map][k] = entity(f, &v)?;
                    } else {
                        existing(&doc, map, k)?;
                        detached(&mut doc, k);
                    }
                    let chain = chain(&mut doc, text(o, "track")?)?;
                    let index = o["index"].as_u64().unwrap_or(chain.len() as u64) as usize;
                    if index > chain.len() {
                        return Err(bad("index", "Index outside chain"));
                    }
                    chain.insert(index, json!(k));
                }
                "device.remove" => {
                    existing(&doc, map, k)?;
                    detached(&mut doc, k);
                    drop_lanes(&mut doc, k);
                    remove(&mut doc, map, k);
                }
                "asset.derive" => {
                    let method = text(o, "method")?;
                    if !matches!(method, "bounce" | "consolidate" | "resample" | "merge") {
                        return Err(bad("method", "Unknown print method"));
                    }
                    let current: Project = serde_json::from_value(doc.clone())?;
                    doc["origins"] = json!(crate::provenance::derive(
                        &current,
                        text(o, "track")?,
                        k,
                        method
                    )?);
                }
                "device.replace" | "asset.relink" => {
                    existing(&doc, map, k)?;
                    doc[map][k] = entity(f, &v)?;
                }
                "preset.save" => {
                    doc["presets"][text(o, "name")?] = existing(&doc, "devices", k)?.clone();
                }
                "preset.load" => {
                    let preset = text(o, "name")?;
                    existing(&doc, "devices", k)?;
                    if let Some(saved) = doc["presets"].get(preset) {
                        doc["devices"][k] = saved.clone();
                    } else if crate::engine::has_preset(preset)
                        || crate::engine::kits().iter().any(|x| x == preset)
                    {
                        doc["devices"][k]["preset"] = json!(preset);
                    } else {
                        return Err(Error::new("E_UNKNOWN_ID", "preset", preset));
                    }
                }
                "param.set" => {
                    existing(&doc, "devices", k)?;
                    doc["devices"][k]["params"][text(o, "param")?] = v;
                }
                "param.automate" => doc[map][k] = typed::<Lane>(&v)?,
                "automation.splice" => {
                    let mut lane: Lane = serde_json::from_value(existing(&doc, map, k)?.clone())?;
                    let count = |name: &str| {
                        o[name]
                            .as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .ok_or_else(|| bad(name, "Expected a nonnegative index"))
                    };
                    let start = count("index")?;
                    let end = start
                        .checked_add(count("remove")?)
                        .filter(|&end| end <= lane.points.len())
                        .ok_or_else(|| bad("remove", "Range exceeds lane length"))?;
                    let points: Vec<Point> = serde_json::from_value(o["points"].clone())?;
                    lane.points.splice(start..end, points);
                    doc[map][k] = json!(lane);
                }
                "automation.clear" => {
                    existing(&doc, map, k)?;
                    remove(&mut doc, map, k);
                }
                "automation.thin" => {
                    let l: Lane = serde_json::from_value(existing(&doc, map, k)?.clone())?;
                    let mut keep = vec![];
                    for p in l.points {
                        while keep.len() >= 2 {
                            let a: &Point = &keep[keep.len() - 2];
                            let b: &Point = keep.last().unwrap();
                            if (b.value - a.value) * (p.at.saturating_sub(b.at)) as f64
                                != (p.value - b.value) * (b.at.saturating_sub(a.at)) as f64
                            {
                                break;
                            }
                            keep.pop();
                        }
                        keep.push(p);
                    }
                    doc[map][k]["points"] = json!(keep);
                }
                "clip.link" => {
                    existing(&doc, map, k)?;
                    doc[map][k]["content"] = json!(text(o, "content")?);
                }
                "clip.unlink" => {
                    let id = text(existing(&doc, map, k)?, "content")?.to_owned();
                    let copy = new_id("cnt", 1);
                    unique(&doc["contents"], &copy)?;
                    doc["contents"][&copy] = existing(&doc, "contents", &id)?.clone();
                    doc[map][k]["content"] = json!(copy);
                    o["content"] = json!(copy);
                }
                _ if verb == "duplicate" || verb == "split" => {
                    let mut copy = existing(&doc, map, k)?.clone();
                    let dest = o["new_id"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| new_id(prefix, 1));
                    unique(&doc[map], &dest)?;
                    o["new_id"] = json!(dest);
                    if f == "track" {
                        let t: Track = serde_json::from_value(copy.clone())?;
                        for (j, key) in t.chain.iter().enumerate() {
                            let d = new_id("dev", j + 2);
                            unique(&doc["devices"], &d)?;
                            doc["devices"][&d] = existing(&doc, "devices", key)?.clone();
                            copy["chain"][j] = json!(d);
                        }
                        let clips = doc["clips"].as_object().unwrap().clone();
                        for (j, mut c) in
                            clips.into_values().filter(|c| c["track"] == k).enumerate()
                        {
                            let cid = new_id("clp", j + 2);
                            unique(&doc["clips"], &cid)?;
                            c["track"] = json!(dest);
                            doc["clips"][cid] = c;
                        }
                    } else {
                        let at = copy["at"]
                            .as_i64()
                            .ok_or_else(|| bad("at", "Expected ticks"))?;
                        let len = copy["length"]
                            .as_i64()
                            .ok_or_else(|| bad("length", "Expected duration"))?;
                        let end = at
                            .checked_add(len)
                            .ok_or_else(|| bad("length", "Overflow"))?;
                        if verb == "split" {
                            let cut = o["at"]
                                .as_i64()
                                .filter(|&x| x > at && x < end)
                                .ok_or_else(|| bad("at", "Split must be inside the clip"))?;
                            let original: Clip = serde_json::from_value(copy)?;
                            if original.loop_ticks.is_some_and(|v| v <= 0)
                                || !(0..=2_000_000_000).contains(&original.offset)
                                || original
                                    .elapsed_frames
                                    .is_some_and(|v| !(0..=1_000_000_000_000).contains(&v))
                                || !(0..=2_000_000_000).contains(&at)
                                || !(1..=2_000_000_000).contains(&len)
                            {
                                return Err(bad("clip", "Invalid trim"));
                            }
                            doc[map][k] = json!(original.section(at, cut));
                            let right = if original.elapsed_frames.is_some()
                                || original.envelope_frames.is_some()
                            {
                                let clock = match &trim_clock {
                                    Some(map) => map,
                                    None => trim_clock.insert(
                                        Project {
                                            tempo: serde_json::from_value(doc["tempo"].clone())?,
                                            sample_rate: project.sample_rate,
                                            ..Default::default()
                                        }
                                        .tempo_map()?,
                                    ),
                                };
                                original.section_in(clock, cut, end)
                            } else {
                                original.section(cut, end)
                            };
                            copy = json!(right);
                        } else {
                            copy["at"] = end.into();
                        }
                    }
                    merge_record(f, &mut copy, &v)?;
                    doc[map][dest] = entity(f, &copy)?;
                }
                _ if f == "notes" => {
                    let mut c: Content = serde_json::from_value(existing(&doc, map, k)?.clone())?;
                    let at = o["at"].as_i64().unwrap_or(0);
                    let end = at.saturating_add(o["length"].as_i64().unwrap_or(i64::MAX));
                    match verb {
                        "add" | "write" => {
                            if verb == "write" {
                                c.notes.retain(|_, n| n.at < at || n.at >= end);
                            }
                            let notes: Vec<Note> = if let Some(s) = o["text"].as_str() {
                                let p: Project = serde_json::from_value(doc.clone())?;
                                parse_notes(s, p.bar_ticks(at))?
                            } else {
                                serde_json::from_value(o["notes"].clone())?
                            };
                            let mut ids = Vec::new();
                            for (j, mut n) in notes.into_iter().enumerate() {
                                let nid = new_id("not", j + 1);
                                n.at = n.at.saturating_add(at);
                                if c.notes.insert(nid.clone(), n).is_some() {
                                    return Err(Error::new("E_DUPLICATE_ID", "note", nid));
                                }
                                ids.push(nid);
                            }
                            o["ids"] = json!(ids);
                        }
                        "update" | "delete" => {
                            let key = text(o, "note")?;
                            let n = c
                                .notes
                                .remove(key)
                                .ok_or_else(|| Error::new("E_UNKNOWN_ID", "note", key))?;
                            if verb == "update" {
                                let mut obj = json!(n);
                                merge(&mut obj, &v)?;
                                c.notes.insert(key.into(), serde_json::from_value(obj)?);
                            }
                        }
                        _ => {
                            for n in c.notes.values_mut().filter(|n| n.at >= at && n.at < end) {
                                n.key = u8::try_from(
                                    i64::from(n.key)
                                        .saturating_add(o["transpose"].as_i64().unwrap_or(0)),
                                )
                                .map_err(|_| bad("transpose", "MIDI key out of range"))?;
                                n.at = n.at.saturating_add(o["shift"].as_i64().unwrap_or(0));
                            }
                        }
                    }
                    doc[map][k] = json!(c);
                }
                _ if create => doc[map][k] = entity(f, &v)?,
                _ if verb == "delete" => {
                    existing(&doc, map, k)?;
                    remove(&mut doc, map, k);
                }
                _ if matches!(verb, "update" | "move" | "resize" | "route") => {
                    let mut obj = existing(&doc, map, k)?.clone();
                    merge_record(f, &mut obj, &v)?;
                    doc[map][k] = entity(f, &obj)?;
                }
                _ => return Err(bad("op", "History actions require their own batch")),
            }
            if doc.get("pins").is_some() && f != "comment" {
                crate::comments::follow(&mut doc, o)?;
            }
            Ok(())
        })();
        res.map_err(|mut e| {
            e.path = format!("ops[{i}].{}", e.path);
            e
        })?;
    }
    Ok(doc)
}

// Include inputs that an edit copied or inspected even if the resulting
// diff writes a different entity, or a field already had the requested value.
pub fn reads(op: &Value, path: &[String], doc: &Value) -> bool {
    let Some(name) = op["op"].as_str() else {
        return false;
    };
    let Some((kind, verb)) = name.split_once('.') else {
        return false;
    };
    let Some(collection) = path.first() else {
        return false;
    };
    let id = op["id"].as_str().unwrap_or("");
    let key = path.get(1).map_or("", String::as_str);
    let field = path.get(2).map_or("", String::as_str);
    if kind == "arrangement" || name == "clip.split" && collection == "tempo" {
        return true;
    }
    if kind == "comment" {
        return collection == "pins" && (id == key || verb == "ripple")
            || matches!(verb, "create" | "repin" | "ripple")
                && matches!(
                    collection.as_str(),
                    "meter" | "tracks" | "clips" | "contents" | "sections"
                );
    }
    if collection == "pins" && crate::comments::affects_pins(op) {
        return true;
    }
    if name == "asset.derive" {
        return true;
    }
    if kind == "pattern" {
        return collection == "meter"
            || collection == "tracks" && op["track"] == key && path.len() == 2;
    }
    if kind == "project" {
        return op["value"].get(collection).is_some();
    }
    if matches!(kind, "key" | "tempo" | "meter" | "chord") {
        return collection
            == match kind {
                "key" => "keys",
                "chord" => "chords",
                k => k,
            };
    }
    if name == "param.set" {
        return collection == "devices"
            && key == id
            && (field == "params" && path.get(3).is_some_and(|k| op["param"] == *k)
                || path.len() == 2);
    }
    if kind == "preset" {
        return collection == "devices" && key == id
            || collection == "presets" && op["name"] == key;
    }
    if name == "clip.unlink" && collection == "contents" && doc["clips"][id]["content"] == key {
        return true;
    }
    if name == "track.duplicate" {
        if collection == "devices"
            && doc["tracks"][id]["chain"]
                .as_array()
                .is_some_and(|c| c.iter().any(|v| v == key))
        {
            return true;
        }
        if collection == "clips" && doc["clips"][key]["track"] == id {
            return true;
        }
    }
    if kind == "notes" && op.get("text").is_some() && collection == "meter" {
        return true;
    }
    if !family(kind).is_some_and(|(map, _)| collection == map && id == key) {
        return false;
    }
    match verb {
        "duplicate" | "split" | "unlink" | "delete" | "remove" | "replace" | "thin" => true,
        "write" | "transform" => field == "notes",
        _ => path.len() == 2 || op["value"].get(field).is_some(),
    }
}

#[cfg(test)]
mod patch_tests {
    use super::*;
    #[test]
    fn single_record_edits_match_full_document_and_replay() {
        let mut p = Project::default();
        p.tracks.insert("trk_a".into(), Track::default());
        p.tracks.insert("trk_b".into(), Track::default());
        p.contents.insert("cnt_a".into(), Content::default());
        for (revision, op) in (1..).zip([
            json!({"op":"track.update","id":"trk_a","value":{"mute":true,"gain_db":-9.25}}),
            json!({"op":"track.update","id":"trk_a","value":{"mute":true}}),
            json!({"op":"notes.add","id":"cnt_a","at":240,"notes":[{"key":61,"length":100},{"key":66,"length":200}]}),
            json!({"op":"notes.add","id":"cnt_a","notes":[{"key":68,"length":120}]}),
        ]) {
            let mut reference = [op.clone()];
            let expected = edit(&p, &mut reference, revision).unwrap();
            let mut actual = [op];
            let (after, changes) = edit_with_diff(&p, &mut actual, revision).unwrap();
            assert_eq!(actual, reference);
            assert_eq!(json!(after), json!(expected));
            let mut doc = json!(p);
            assert_eq!(changes, diff(&doc, &json!(expected)));
            for change in changes {
                change.apply(&mut doc).unwrap();
            }
            assert_eq!(doc, json!(expected));
            p = after;
        }
        for op in [
            json!({"op":"track.update","id":"trk_a","value":{"output":"trk_missing"}}),
            json!({"op":"track.update","id":"trk_a","value":{"unexpected":true}}),
            json!({"op":"notes.add","id":"cnt_a","notes":[{"key":150,"length":100}]}),
        ] {
            let full = edit(&p, &mut [op.clone()], 18).unwrap_err();
            let narrow = edit_with_diff(&p, &mut [op], 18).unwrap_err();
            assert_eq!(narrow.to_string(), full.to_string());
        }
    }
    #[test]
    fn point_deltas_are_compact_and_reversible() {
        let a = json!({"points":(0..500).map(|at|json!({"at":at,"value":1})).collect::<Vec<_>>()});
        for insert in [false, true] {
            let mut b = a.clone();
            if insert {
                b["points"].as_array_mut().unwrap().remove(250);
            } else {
                b["points"][250]["value"] = json!(42);
            }
            let d = diff(&a, &b);
            assert!(serde_json::to_vec(&d).unwrap().len() < 180);
            let mut v = a.clone();
            for c in &d {
                c.apply(&mut v).unwrap()
            }
            assert_eq!(v, b);
            for c in d.iter().rev() {
                c.reverse().apply(&mut v).unwrap()
            }
            assert_eq!(v, a);
        }
    }
    #[test]
    fn referenced_track_requires_cascade() {
        let mut p = Project::default();
        p.tracks.insert(
            "trk_a".into(),
            Track {
                output: "trk_b".into(),
                ..Default::default()
            },
        );
        p.tracks.insert("trk_b".into(), Track::default());
        let mut op = json!({"op":"track.delete","id":"trk_b"});
        assert_eq!(edit(&p, &mut [op.clone()], 2).unwrap_err().code, "E_IN_USE");
        op["cascade"] = true.into();
        assert_eq!(
            edit(&p, &mut [op], 2).unwrap().tracks["trk_a"].output,
            "master"
        );
    }
}
