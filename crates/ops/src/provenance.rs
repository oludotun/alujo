//! Resolve source records outside the audio path. Old journals keep their
//! original checksums. Identity follows PCM and content, never display names.
use crate::{Error, Result, model::*};
use alujo_model::rules::digest;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
type Ids = BTreeSet<String>;

#[derive(Clone, Default, Serialize)]
pub struct Index {
    pub origins: Map<Value>,
    pub assets: Map<Ids>,
    pub contents: Map<Ids>,
    pub clips: Map<Ids>,
    pub freezes: Map<Ids>,
}
fn id_for(v: Value) -> String {
    format!("ori_{}", &digest(v)[..24])
}
fn strings(v: &Value) -> Ids {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
fn problem(msg: &str) -> Error {
    Error::new("E_PROVENANCE", "origins", msg)
}
fn source(kind: &str, author: &str, original: bool) -> Value {
    json!({"kind":kind,"parents":[],"author":author,"contains_original_recording":original,"contains_generated":kind=="generated","licence":"unspecified"})
}
impl Index {
    pub fn new(p: &Project) -> Result<Self> {
        let mut out = Self::default();
        for (id, v) in &p.origins {
            let Some(kind) = v["kind"].as_str() else {
                continue;
            };
            if !matches!(
                kind,
                "human" | "recording" | "import" | "derived" | "generated"
            ) {
                continue;
            }
            let mut assets = strings(&v["assets"]);
            let mut contents = strings(&v["contents"]);
            // Older takes stored clip IDs only.
            for cid in strings(&v["clips"]) {
                if let Some(c) = p.clips.get(&cid) {
                    if v.get("contents").is_none() {
                        contents.insert(c.content.clone());
                    }
                    if v.get("assets").is_none()
                        && let Some(hash) =
                            p.contents.get(&c.content).and_then(|c| c.asset.as_ref())
                    {
                        assets.insert(hash.clone());
                    }
                }
            }
            let mut record = source(
                kind,
                kind,
                kind == "recording"
                    || (kind == "import" && !assets.is_empty())
                    || v["contains_original_recording"] == true,
            );
            for key in [
                "author",
                "licence",
                "model",
                "seed",
                "prompt",
                "method",
                "source_hash",
            ] {
                if let Some(value) = v.get(key).filter(|x| x.is_string() || x.is_u64()) {
                    record[key] = value.clone();
                }
            }
            if record.get("prompt").is_some()
                && record["prompt"]
                    .as_str()
                    .is_none_or(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(problem("Only prompt digests can be disclosed"));
            }
            if let Some(path) = v["original"]
                .as_str()
                .and_then(|s| s.strip_prefix("originals/"))
                && let Some((hash, _)) = path.split_once('.')
                && hash.len() == 64
                && hash.bytes().all(|c| c.is_ascii_hexdigit())
            {
                record["source_hash"] = json!(hash);
            }
            if kind == "generated" && record["model"].as_str().is_none_or(|s| s.trim().is_empty()) {
                return Err(problem("Generated material requires a model identifier"));
            }
            let parents = strings(&v["parents"]);
            if v.get("parents").is_some()
                && v["parents"]
                    .as_array()
                    .is_none_or(|a| a.len() != parents.len())
            {
                return Err(problem("Invalid origin parents"));
            }
            if assets.len() == 1
                && let Some(hash) = assets
                    .first()
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                record["asset_hash"] = json!(hash);
            }
            record["parents"] = json!(parents);
            out.origins.insert(id.clone(), record);
            for key in contents {
                // Do not transfer a detached asset's identity through a reused content ID.
                if let Some(c) = p.contents.get(&key)
                    && (assets.is_empty() || c.asset.as_ref().is_some_and(|k| assets.contains(k)))
                {
                    out.contents.entry(key).or_default().insert(id.clone());
                }
            }
            for hash in assets {
                if p.assets.contains_key(&hash) {
                    out.assets.entry(hash).or_default().insert(id.clone());
                }
            }
        }
        // Resolve parents in topological order. Never trust a derived flag.
        let mut children: Map<Vec<String>> = Map::new();
        let mut needed: Map<usize> = Map::new();
        let mut ready = vec![];
        for (id, v) in &out.origins {
            let parents = strings(&v["parents"]);
            if parents.is_empty() {
                ready.push(id.clone());
            } else {
                needed.insert(id.clone(), parents.len());
            }
            for parent in parents {
                if !out.origins.contains_key(&parent) {
                    return Err(problem("Missing source parent"));
                }
                children.entry(parent).or_default().push(id.clone());
            }
        }
        while let Some(id) = ready.pop() {
            let original = out.origins[&id]["contains_original_recording"] == true;
            let ai = out.origins[&id]["kind"] == "generated"
                || out.origins[&id]["contains_generated"] == true;
            out.origins.get_mut(&id).unwrap()["contains_generated"] = json!(ai);
            for child in children.get(&id).into_iter().flatten() {
                let record = out.origins.get_mut(child).unwrap();
                if original {
                    record["contains_original_recording"] = json!(true);
                }
                if ai {
                    record["contains_generated"] = json!(true);
                }
                let count = needed.get_mut(child).unwrap();
                *count -= 1;
                if *count == 0 {
                    ready.push(child.clone());
                }
            }
        }
        if needed.values().any(|&n| n > 0) {
            return Err(problem("Circular source history"));
        }
        for (hash, asset) in &p.assets {
            if !out.assets.contains_key(hash) {
                let id = id_for(json!(["asset", hash]));
                let mut record = source(
                    if asset.tags.iter().any(|s| s == "recording") {
                        "recording"
                    } else {
                        "import"
                    },
                    "legacy",
                    true,
                );
                record["licence"] = json!(asset.licence);
                record["asset_hash"] = json!(hash);
                out.origins.entry(id.clone()).or_insert(record);
                out.assets.entry(hash.clone()).or_default().insert(id);
            }
        }
        for (key, c) in &p.contents {
            let set = out.contents.entry(key.clone()).or_default();
            if let Some(hash) = &c.asset {
                set.extend(
                    out.assets
                        .get(hash)
                        .ok_or_else(|| problem("Unknown source asset"))?
                        .iter()
                        .cloned(),
                );
            }
            if set.is_empty() {
                let id = id_for(json!(["content", key]));
                out.origins
                    .entry(id.clone())
                    .or_insert_with(|| source("human", "project", false));
                set.insert(id);
            }
        }
        for (key, clip) in &p.clips {
            let mut set = out
                .contents
                .get(&clip.content)
                .cloned()
                .ok_or_else(|| problem("Unknown clip content"))?;
            if let Some(t) = p.tracks.get(&clip.track) {
                let c = p
                    .contents
                    .get(&clip.content)
                    .ok_or_else(|| problem("Unknown content"))?;
                for device in t
                    .chain
                    .iter()
                    .filter_map(|d| p.devices.get(d))
                    .filter(|d| !d.bypass)
                {
                    for region in &device.regions {
                        if c.notes.values().any(|n| {
                            !n.mute
                                && (i32::from(region.lo)..=i32::from(region.hi)).contains(
                                    &i32::from(n.key)
                                        .saturating_add(clip.transpose)
                                        .clamp(0, 127),
                                )
                        }) {
                            set.extend(
                                out.assets.get(&region.asset).into_iter().flatten().cloned(),
                            );
                        }
                    }
                }
            }
            out.clips.insert(key.clone(), set);
        }
        if p.devices.values().any(|d| d.frozen.is_some()) {
            let key = p.freeze_key();
            for (track, chain) in p
                .tracks
                .iter()
                .map(|(k, t)| (k.as_str(), &t.chain))
                .chain([("master", &p.master)])
            {
                for device in chain
                    .iter()
                    .filter_map(|id| p.devices.get(id))
                    .filter(|d| !d.bypass)
                {
                    if let Some(f) = device.frozen.as_ref().filter(|f| f.key == key) {
                        let ids = out
                            .inputs(p, track, None)
                            .into_values()
                            .flatten()
                            .collect::<Ids>();
                        out.freezes.entry(f.pcm.clone()).or_default().extend(ids);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn ancestors(&self, mut ids: Ids) -> Ids {
        let mut work = ids.iter().cloned().collect::<Vec<_>>();
        while let Some(id) = work.pop() {
            let Some(source) = self.origins.get(&id) else {
                continue;
            };
            for parent in strings(&source["parents"]) {
                if ids.insert(parent.clone()) {
                    work.push(parent)
                }
            }
        }
        ids
    }

    fn inputs(&self, p: &Project, target: &str, range: Option<[i64; 2]>) -> Map<Ids> {
        let tracks = feeds(p, target);
        p.clips
            .iter()
            .filter(|(_, c)| {
                !c.mute
                    && tracks.contains(&c.track)
                    && range.is_none_or(|[a, b]| c.at < b && c.at.saturating_add(c.length) > a)
            })
            .map(|(id, _)| (id.clone(), self.clips[id].clone()))
            .collect()
    }
    pub fn disclosure(&self, p: &Project, target: &str, range: Option<[i64; 2]>) -> Value {
        self.describe(p, target, range, self.inputs(p, target, range))
    }
    /// The renderer supplies source tracks and whether each path can have a
    /// tail. Keep the actual export interval in the signed disclosure.
    pub fn routed_disclosure(
        &self,
        p: &Project,
        target: &str,
        range: Option<[i64; 2]>,
        sources: &Map<bool>,
    ) -> Value {
        let clips = p
            .clips
            .iter()
            .filter(|(_, c)| {
                !c.mute
                    && sources.get(&c.track).is_some_and(|history| {
                        range.is_none_or(|[start, end]| {
                            // Note voices can release into the dry tap or a
                            // separate sampler bus before any insert runs.
                            c.at < end
                                && (*history
                                    || !p.contents[&c.content].notes.is_empty()
                                    || c.at.saturating_add(c.length) > start)
                        })
                    })
            })
            .map(|(id, _)| (id.clone(), self.clips[id].clone()))
            .collect();
        self.describe(p, target, range, clips)
    }
    fn describe(
        &self,
        p: &Project,
        target: &str,
        range: Option<[i64; 2]>,
        clips: Map<Ids>,
    ) -> Value {
        let ids = self.ancestors(clips.values().flatten().cloned().collect());
        let mut generated = Ids::new();
        let mut original = Ids::new();
        let mut parts = Map::new();
        for (cid, set) in clips {
            let lineage = self.ancestors(set.clone());
            let ai = lineage
                .iter()
                .any(|k| self.origins[k]["kind"] == "generated");
            let recorded = lineage
                .iter()
                .any(|k| self.origins[k]["contains_original_recording"] == true);
            if ai {
                generated.insert(cid.clone());
            }
            if recorded {
                original.insert(cid.clone());
            }
            let clip = &p.clips[&cid];
            parts.insert(
                cid,
                json!({"track":clip.track,"content":clip.content,"asset":p.contents[&clip.content].asset,"origins":set,
                "contains_generated":ai,"contains_original_recording":recorded}),
            );
        }
        let records: Map<_> = ids
            .iter()
            .map(|id| (id.clone(), &self.origins[id]))
            .collect();
        json!({"version":1,"target":target,"range":range,"parts":parts,"origins":records,
            "generated":generated,"original_recordings":original,"contains_original_recording":!original.is_empty(),"contains_generated":!generated.is_empty()})
    }
}

// Follow bus, send, sidechain and sampler routes. Include detector inputs
// conservatively. An explicitly soloed bus may still need non-solo wet feeds.
fn feeds(p: &Project, target: &str) -> Ids {
    let mut solos: Ids = p
        .tracks
        .iter()
        .filter(|(_, t)| t.solo)
        .map(|(id, _)| id.clone())
        .collect();
    loop {
        let n = solos.len();
        for (id, t) in &p.tracks {
            if solos.contains(&t.output) {
                solos.insert(id.clone());
            }
        }
        if n == solos.len() {
            break;
        }
    }
    let mut audible = solos.clone();
    audible.insert("master".into());
    audible.extend(
        p.tracks
            .iter()
            .filter(|(_, t)| solos.is_empty() || t.solo_safe)
            .map(|(id, _)| id.clone()),
    );
    loop {
        let n = audible.len();
        for (id, t) in &p.tracks {
            if audible.contains(id) {
                audible.insert(t.output.clone());
            }
        }
        for s in p.sends.values() {
            if audible.contains(&s.from) {
                audible.insert(s.to.clone());
            }
        }
        if n == audible.len() {
            break;
        }
    }
    let mut ids = Ids::new();
    if !audible.contains(target) {
        return ids;
    }
    let mut stack = vec![target.to_owned()];
    while let Some(dst) = stack.pop() {
        if p.tracks.get(&dst).is_some_and(|t| t.mute) || !ids.insert(dst.clone()) {
            continue;
        }
        let carries = |from: &str| !audible.contains(&dst) || audible.contains(from);
        for (id, t) in &p.tracks {
            let routed = t.output == dst
                || t.chain
                    .iter()
                    .filter_map(|k| p.devices.get(k))
                    .any(|d| !d.bypass && d.regions.iter().any(|r| r.bus.as_ref() == Some(&dst)));
            if routed && carries(id) {
                stack.push(id.clone());
            }
        }
        for send in p.sends.values() {
            if send.to == dst && (carries(&send.from) || solos.contains(&dst)) {
                stack.push(send.from.clone());
            }
        }
        let chain = p.tracks.get(&dst).map_or(&p.master, |t| &t.chain);
        for d in chain
            .iter()
            .filter_map(|k| p.devices.get(k))
            .filter(|d| !d.bypass)
        {
            if let Some(side) = &d.sidechain {
                stack.push(side.clone());
            }
        }
    }
    ids
}

/// Snapshot dependencies before a destructive print. Insert parents for
/// virtual (hand-authored or legacy) sources so later deletes cannot erase them.
pub fn derive(p: &Project, track: &str, asset: &str, method: &str) -> Result<Map<Value>> {
    if track != "master" && !p.tracks.contains_key(track) {
        return Err(problem("Unknown source track"));
    }
    if !p.assets.contains_key(asset) {
        return Err(problem("Missing print asset"));
    }
    let index = Index::new(p)?;
    let parents = index
        .inputs(p, track, None)
        .into_values()
        .flatten()
        .collect::<Ids>();
    let mut records = p.origins.clone();
    for id in &parents {
        records
            .entry(id.clone())
            .or_insert_with(|| index.origins[id].clone());
    }
    let mut record = source(
        "derived",
        "project",
        parents
            .iter()
            .any(|id| index.origins[id]["contains_original_recording"] == true),
    );
    record["method"] = json!(method);
    record["assets"] = json!([asset]);
    record["parents"] = json!(parents);
    let id = id_for(record.clone());
    records.insert(id, record);
    Ok(records)
}
