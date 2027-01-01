//! Feedback belongs to the project journal. Resolve locations against the
//! current arrangement instead of caching track names, pitches or positions.
use crate::{Error, Result, model::*, ops::bad};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Default, Debug, Serialize)]
pub struct Location {
    pub track: Option<String>,
    pub tick: Option<i64>,
    pub bar: Option<i64>,
    pub key: Option<i32>,
    pub outside: bool,
}

fn note_at(c: &Clip, n: &Note) -> Option<i64> {
    let shift = |k: &str| {
        n.expr
            .get(k)
            .and_then(|v| v.first())
            .map_or(0, |v| (v.value as i64).clamp(-1_000_000, 1_000_000))
    };
    let at =
        n.at.saturating_add(shift("timing"))
            .saturating_add(shift("humanise"))
            .max(0);
    let local = if let Some(loop_ticks) = c.loop_ticks {
        if loop_ticks <= 0 || at >= loop_ticks {
            return None;
        }
        let pos = at - c.offset.rem_euclid(loop_ticks);
        if pos.saturating_add(n.length) <= 0 {
            pos + loop_ticks
        } else {
            pos
        }
    } else {
        at.saturating_sub(c.offset)
    };
    (local < c.length && local.saturating_add(n.length) > 0)
        .then(|| c.at.saturating_add(local.max(0)))
}

/// None means a missing target. A trimmed note retains its identity and can
/// reappear when the clip is extended.
pub fn locate(p: &Project, pin: &Pin) -> Option<Location> {
    if pin.detached {
        return None;
    }
    let mut out = Location::default();
    match &pin.target {
        Anchor::Bar { bar, section } => {
            let index = i64::from(bar.checked_sub(1)?);
            let at = if let Some(id) = section {
                let s = p.sections.get(id)?;
                let pos = p.bar_position(s.at) + index as f64;
                let tick = p.bar_tick(pos);
                out.outside = tick >= s.at + s.length;
                tick
            } else {
                p.bar_tick(index as f64)
            };
            out.tick = Some(at);
        }
        Anchor::Track { track } => {
            p.tracks.get(track)?;
            out.track = Some(track.clone())
        }
        Anchor::Note { clip, note } => {
            let c = p.clips.get(clip)?;
            if pin.source.as_ref() != Some(&c.content) {
                return None;
            }
            let n = p.contents.get(&c.content)?.notes.get(note)?;
            out.tick = note_at(c, n);
            out.outside = out.tick.is_none();
            out.track = Some(c.track.clone());
            out.key = Some((i32::from(n.key) + c.transpose).clamp(0, 127));
        }
    }
    out.bar = out.tick.map(|t| p.bar_at(t).0 + 1);
    Some(out)
}

pub fn row(p: &Project, id: &str, pin: &Pin) -> Value {
    let location = locate(p, pin);
    json!({"id":id,"target":pin.target,"text":pin.text,"resolved":pin.resolved,
        "detached":location.is_none(),"location":location})
}

fn missing(id: &str) -> Error {
    Error::new("E_UNKNOWN_ID", "comment", id)
}
pub(super) fn apply(doc: &mut Value, op: &Value) -> Result<()> {
    let id = op["id"].as_str().unwrap_or_default();
    let action = op["op"].as_str().unwrap_or_default();
    if action == "comment.ripple" {
        let at = op["at"].as_i64().unwrap_or(-1);
        let delta = op["delta"].as_i64().unwrap_or(0);
        if !(0..=2_000_000_000).contains(&at) || delta == 0 || delta.unsigned_abs() > 2_000_000_000
        {
            return Err(bad("delta", "Expected a nonzero time edit in ticks"));
        }
        let p: Project = serde_json::from_value(doc.clone())?;
        p.validate()?;
        for (key, pin) in &p.pins {
            if let Anchor::Bar { bar, section: None } = &pin.target
                && !pin.detached
            {
                let tick = p.bar_tick(f64::from(*bar - 1));
                if tick < at {
                    continue;
                }
                if tick + delta < at {
                    doc["pins"][key]["detached"] = json!(true)
                } else {
                    doc["pins"][key]["target"]["bar"] = json!(p.bar_at(tick + delta).0 + 1)
                }
            }
        }
        return Ok(());
    }
    if action != "comment.create" && doc["pins"].get(id).is_none() {
        return Err(missing(id));
    }
    match action {
        "comment.create" | "comment.repin" => {
            let target: Anchor = serde_json::from_value(op["target"].clone())?;
            let p: Project = serde_json::from_value(doc.clone())?;
            p.validate()?;
            let source = if let Anchor::Note { clip, .. } = &target {
                p.clips.get(clip).map(|c| c.content.clone())
            } else {
                None
            };
            let mut pin = Pin {
                target,
                source,
                text: op["text"].as_str().unwrap_or_default().to_string(),
                resolved: false,
                detached: false,
            };
            if action == "comment.repin" {
                pin.text.clone_from(&p.pins[id].text);
                pin.resolved = p.pins[id].resolved;
            }
            if matches!(pin.target,Anchor::Bar{bar,..} if !(1..=1_000_000).contains(&bar)) {
                return Err(bad("bar", "Expected a one-based bar number"));
            }
            let pos = locate(&p, &pin).ok_or_else(|| missing("Unknown comment target"))?;
            if pos.tick.is_some_and(|t| t > 2_000_000_000) || pos.outside {
                return Err(bad(
                    "target",
                    "Outside the clip, section or supported timeline",
                ));
            }
            doc["pins"][id] = json!(pin);
        }
        "comment.update" => doc["pins"][id]["text"] = op["text"].clone(),
        "comment.resolve" | "comment.reopen" => {
            doc["pins"][id]["resolved"] = json!(action == "comment.resolve")
        }
        "comment.delete" => {
            doc["pins"].as_object_mut().unwrap().remove(id);
        }
        _ => return Err(bad("op", "Unsupported comment operation")),
    }
    Ok(())
}

pub(super) fn affects_pins(op: &Value) -> bool {
    let action = op["op"].as_str().unwrap_or_default();
    matches!(
        action,
        "clip.split"
            | "clip.unlink"
            | "clip.link"
            | "clip.delete"
            | "track.delete"
            | "section.delete"
            | "notes.delete"
            | "notes.write"
            | "content.update"
            | "content.delete"
    ) || matches!(action, "clip.update" | "clip.move" | "clip.resize")
        && op["value"].get("content").is_some()
}

/// Only identity-changing edits rewrite pins. This runs inside the original
/// operation batch so a split or removal and its pin changes undo together.
pub(super) fn follow(doc: &mut Value, op: &Value) -> Result<()> {
    if !affects_pins(op) {
        return Ok(());
    }
    let id = op["id"].as_str().unwrap_or_default();
    let action = op["op"].as_str().unwrap_or_default();
    let mut pins = doc["pins"].take();
    for pin in pins.as_object_mut().unwrap().values_mut() {
        if pin["detached"] == true {
            continue;
        }
        let target = &pin["target"];
        let lost = match target["kind"].as_str() {
            Some("track") => action == "track.delete" && target["track"] == id,
            Some("bar") => action == "section.delete" && target["section"] == id,
            Some("note") => {
                let clip = target["clip"].as_str().unwrap_or_default();
                let note = target["note"].as_str().unwrap_or_default();
                let source = pin["source"].as_str().unwrap_or_default();
                let c = &doc["clips"][clip];
                if action == "clip.unlink" && clip == id {
                    pin["source"] = c["content"].clone();
                    continue;
                }
                let n = &doc["contents"][source]["notes"][note];
                if action == "clip.split" && clip == id && !n.is_null() {
                    let right = op["new_id"].as_str().unwrap_or_default();
                    let left: Clip = serde_json::from_value(c.clone())?;
                    let n: Note = serde_json::from_value(n.clone())?;
                    if note_at(&left, &n).is_none() {
                        let other: Clip = serde_json::from_value(doc["clips"][right].clone())?;
                        if other.content == source && note_at(&other, &n).is_some() {
                            pin["target"]["clip"] = json!(right);
                        }
                    }
                    continue;
                }
                c.is_null()
                    || c["content"] != source
                    || (n.is_null()
                        && matches!(
                            action,
                            "notes.delete" | "notes.write" | "content.update" | "content.delete"
                        ))
            }
            _ => false,
        };
        if lost {
            pin["detached"] = json!(true)
        }
    }
    doc["pins"] = pins;
    Ok(())
}
