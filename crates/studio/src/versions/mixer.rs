//! A snapshot pins a revision and selected device IDs. Recall copies only
//! mix controls on surviving channels. It cannot replace the arrangement.
use super::*;

fn ids(options: &Value, key: &str) -> Result<Vec<String>> {
    match options.get(key) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(v) => Ok(serde_json::from_value(v.clone())?),
    }
}
pub(super) fn devices(p: &Project, options: &Value) -> Result<Vec<String>> {
    let ids = if options.get("devices").is_none_or(Value::is_null) {
        p.devices.keys().cloned().collect()
    } else {
        ids(options, "devices")?
    };
    if ids.iter().any(|id| !p.devices.contains_key(id)) {
        return Err(bad("Unknown device in snapshot"));
    }
    Ok(ids)
}
pub(super) fn recall(
    to: &mut Project,
    from: &Project,
    snap: &Value,
    options: &Value,
) -> Result<()> {
    let tracks = ids(options, "tracks")?;
    let fields = ids(options, "fields")?;
    if tracks
        .iter()
        .any(|t| t != "master" && (!to.tracks.contains_key(t) || !from.tracks.contains_key(t)))
    {
        return Err(bad(
            "A requested track is missing from this snapshot or branch",
        ));
    }
    if fields.iter().any(|f| {
        !matches!(
            f.as_str(),
            "level" | "pan" | "mute" | "solo" | "sends" | "devices" | "bypass"
        ) && !f.starts_with("param.")
    }) {
        return Err(bad("Unknown mixer control"));
    }
    let enabled = |f: &str| fields.is_empty() || fields.iter().any(|s| s == f);
    let selected = |id: &str| tracks.is_empty() || tracks.iter().any(|t| t == id);
    for (id, t) in &mut to.tracks {
        if !selected(id) {
            continue;
        }
        let Some(old) = from.tracks.get(id) else {
            continue;
        };
        if enabled("level") {
            t.gain_db = old.gain_db
        }
        if enabled("pan") {
            t.pan = old.pan;
            t.pan_mode.clone_from(&old.pan_mode);
            t.pan_right = old.pan_right
        }
        if enabled("mute") {
            t.mute = old.mute
        }
        if enabled("solo") {
            t.solo = old.solo;
            t.solo_safe = old.solo_safe
        }
    }
    if enabled("sends") {
        for (id, s) in &mut to.sends {
            if selected(&s.from)
                && let Some(old) = from.sends.get(id)
                && old.from == s.from
                && old.to == s.to
            {
                s.gain_db = old.gain_db;
                s.pre = old.pre;
                s.before_fx = old.before_fx;
            }
        }
    }
    let wanted = ids(options, "devices")?;
    let saved = ids(snap, "devices")?;
    if wanted
        .iter()
        .any(|id| !saved.contains(id) || !to.devices.contains_key(id))
    {
        return Err(bad("Device missing from snapshot or current mixer"));
    }
    for (channel, chain) in to
        .tracks
        .iter()
        .map(|(k, t)| (k.as_str(), &t.chain))
        .chain([("master", &to.master)])
    {
        if !selected(channel) {
            continue;
        }
        for id in chain {
            if !saved.contains(id) || !wanted.is_empty() && !wanted.contains(id) {
                continue;
            }
            let (Some(d), Some(old)) = (to.devices.get_mut(id), from.devices.get(id)) else {
                continue;
            };
            let identity = |d: &Device| d.plugin.as_ref().map(|p| (p.id.clone(), p.binary.clone()));
            if d.kind != old.kind || identity(d) != identity(old) {
                continue;
            }
            if enabled("bypass") {
                d.bypass = old.bypass
            }
            if enabled("devices") {
                d.params.clone_from(&old.params);
                d.preset.clone_from(&old.preset);
                if let (Some(p), Some(prev)) = (&mut d.plugin, &old.plugin) {
                    p.state.clone_from(&prev.state)
                }
            } else {
                for name in fields.iter().filter_map(|f| f.strip_prefix("param.")) {
                    if let Some(v) = old.params.get(name) {
                        d.params.insert(name.into(), *v);
                    } else {
                        d.params.remove(name);
                    }
                }
            }
        }
    }
    validate(to)
}
