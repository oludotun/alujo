//! Offline printing runs on a control worker. Only committed, content-addressed
//! samples enter the deterministic graph.
use super::*;
use alujo_studio::{Error, Result};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// A fresh performance of a varying processor can change even when the
/// project key is identical. Invalidate later taps, returns and detectors
/// in the same journal transaction. Never discard independent track prints.
fn affected(p: &Project, ids: &BTreeSet<String>) -> BTreeSet<String> {
    let mut changed = ids.clone();
    let mut inputs = BTreeSet::new();
    let mut outputs = BTreeSet::new();
    loop {
        let previous = (changed.len(), inputs.len(), outputs.len());
        for (name, chain) in p
            .tracks
            .iter()
            .map(|(id, t)| (id.as_str(), &t.chain))
            .chain([("master", &p.master)])
        {
            let mut dirty = inputs.contains(name);
            for id in chain {
                let d = &p.devices[id];
                dirty |= ids.contains(id)
                    || d.sidechain
                        .as_ref()
                        .is_some_and(|source| outputs.contains(source.as_str()));
                if dirty && d.frozen.is_some() {
                    changed.insert(id.clone());
                }
            }
            if dirty {
                outputs.insert(name);
                if let Some(t) = p.tracks.get(name) {
                    inputs.insert(t.output.as_str());
                }
            }
        }
        for s in p.sends.values() {
            if (if s.before_fx { &inputs } else { &outputs }).contains(s.from.as_str()) {
                inputs.insert(s.to.as_str());
            }
        }
        if previous == (changed.len(), inputs.len(), outputs.len()) {
            break;
        }
    }
    changed
}
pub fn unfreeze_ops(p: &Project, id: &str) -> Vec<Value> {
    affected(p, &BTreeSet::from([id.into()]))
        .into_iter()
        .map(|id| json!({"op":"device.update","id":id,"value":{"frozen":null}}))
        .collect()
}

pub fn freeze(root: &Path, p: &Project, ids: &BTreeSet<String>) -> Result<Project> {
    let mut next = p.clone();
    if ids.is_empty() {
        return Ok(next);
    }
    for id in &affected(p, ids) {
        next.devices
            .get_mut(id)
            .ok_or_else(|| Error::new("E_UNKNOWN_ID", id, "Missing insert"))?
            .frozen = None;
    }
    let db = catalog().unwrap_or_default();
    let audio = engine::Graph::print(&next, root, ids, |id, d| {
        let insert = Insert::prepare(&db, root, &next, id, d, Arc::default(), true)
            .map_err(|e| Error::new("E_VERIFY", id, e))?;
        Ok(Box::new(insert))
    })?;
    let key = next.freeze_key();
    for (id, samples) in audio {
        let mut data = Vec::with_capacity(samples.len() * 8);
        for v in samples.into_iter().flatten() {
            if !v.is_finite() {
                return Err(Error::new("E_VERIFY", &id, "Nonfinite plugin output"));
            }
            data.extend(v.to_le_bytes());
        }
        let pcm = blake3::hash(&data).to_hex().to_string();
        atomic(&root.join(format!("assets/{pcm}.freeze")), &data)?;
        next.devices.get_mut(&id).unwrap().frozen = Some(Freeze {
            key: key.clone(),
            pcm,
        });
    }
    Ok(next)
}
pub fn freeze_all(root: &Path, p: &Project) -> Result<Project> {
    let key = p.freeze_key();
    let mut ids = BTreeSet::new();
    for (chain, multi) in p
        .tracks
        .values()
        .map(|t| (&t.chain, t.channels > 2))
        .chain([(&p.master, false)])
    {
        for id in chain.iter().rev() {
            let d = &p.devices[id];
            if d.bypass {
                continue;
            }
            if d.frozen.as_ref().is_some_and(|f| f.key == key) {
                if multi { continue } else { break }
            }
            if d.plugin.is_some() {
                ids.insert(id.clone());
                if !multi {
                    break;
                }
            }
        }
    }
    if !ids.is_empty() {
        // If auto-print refreshes a dependency, also replace any valid
        // downstream taps so the bundle captures one consistent performance.
        ids.extend(affected(p, &ids).into_iter().filter(|id| {
            let d = &p.devices[id];
            !d.bypass && d.frozen.as_ref().is_some_and(|f| f.key == key)
        }));
    }
    freeze(root, p, &ids)
}
pub fn freeze_ops(before: &Project, after: &Project) -> Vec<Value> {
    after
        .devices
        .iter()
        .filter(|(id, d)| {
            before
                .devices
                .get(*id)
                .is_some_and(|old| d.frozen != old.frozen)
        })
        .map(|(id, d)| json!({"op":"device.update","id":id,"value":{"frozen":d.frozen}}))
        .collect()
}
