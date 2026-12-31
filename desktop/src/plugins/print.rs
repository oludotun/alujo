//! Offline printing runs on a control worker. Only committed, content-addressed
//! samples enter the deterministic graph.
use super::*;
use alujo_studio::{Error, Result};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn freeze(root: &Path, p: &Project, ids: &BTreeSet<String>) -> Result<Project> {
    let mut next = p.clone();
    if ids.is_empty() {
        return Ok(next);
    }
    for id in ids {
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
