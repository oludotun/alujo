//! Model-free production engines. Store only the seed, parameters and a
//! prompt digest. The journal contains the resulting notes or verified PCM.
use super::*;
use alujo_dsp::{Stereo, pcm_hash};
use alujo_studio::{audio, engine, formats, rules::digest, song};

const MODEL: &str = "alujo-native-study-v1";
const BAR: i64 = 61440;
pub fn recipe(s: &Store, kind: &str, args: &Value) -> Result<Value> {
    let p = &s.project;
    let at = args["at"].as_i64().unwrap_or(0);
    let bars = args["bars"].as_i64().ok_or_else(|| bad("Supply bars"))?;
    let seed = args["seed"].as_u64().ok_or_else(|| bad("Supply seed"))?;
    let end = at
        .checked_add(BAR * bars)
        .filter(|&t| t <= 2_000_000_000)
        .ok_or_else(|| bad("Outside timeline"))?;
    let meter = p
        .meter
        .iter()
        .rev()
        .find(|x| x.at <= at)
        .ok_or_else(|| bad("Missing meter"))?;
    let tempo = p
        .tempo
        .iter()
        .rev()
        .find(|x| x.at <= at)
        .ok_or_else(|| bad("Missing tempo"))?;
    let inside = |tick| at < tick && tick < end;
    if meter.numerator != 4
        || meter.denominator != 4
        || p.meter.iter().any(|x| inside(x.at))
        || p.tempo.iter().any(|x| inside(x.at))
        || tempo.linear
        || p.bpm_at(at) < 40.
    {
        return Err(bad("Use constant tempo of at least 40 BPM and a 4/4 range"));
    }
    let tonic = args["tonic"].as_u64().unwrap_or_else(|| {
        p.keys
            .iter()
            .rev()
            .find(|k| k.at <= at)
            .map_or(0, |k| k.tonic as u64)
    });
    let mut recipe = json!({"workflow":kind,"rate":p.sample_rate,"at":at,"bpm":p.bpm_at(at),"seed":seed,
        "tonic":tonic,"bars":bars,"role":args["role"].as_str().unwrap_or("arrangement"),"model":MODEL});
    if let Some(prompt) = args["prompt"].as_str() {
        if prompt.len() > 2048 {
            return Err(bad("Prompt exceeds 2048 bytes"));
        }
        recipe["prompt"] = json!(blake3::hash(prompt.as_bytes()).to_string());
    }
    Ok(recipe)
}
fn study(r: &Value) -> Result<Project> {
    let mut seed = r["seed"].as_u64().ok_or_else(|| bad("Missing seed"))?;
    if let Some(prompt) = r["prompt"].as_str() {
        seed ^= u64::from_str_radix(prompt.get(..16).unwrap_or(""), 16)
            .map_err(|_| bad("Invalid prompt digest"))?;
    }
    let mut p = song::generate(
        seed,
        2,
        r["bars"].as_u64().unwrap_or(0) as usize,
        r["rate"].as_u64().unwrap_or(0) as u32,
    )?;
    p.tempo = serde_json::from_value(json!([{"at":0,"bpm":r["bpm"]}]))?;
    let tonic = r["tonic"].as_i64().unwrap_or(0) as i32;
    let shift = (tonic - i32::from(p.keys[0].tonic) + 6).rem_euclid(12) - 6;
    p.keys[0].tonic = tonic as u8;
    for chord in &mut p.chords {
        chord.root = (i32::from(chord.root) + shift).rem_euclid(12) as u8
    }
    p.tracks
        .retain(|_, t| r["role"] == "arrangement" || r["role"] == t.role);
    p.clips.retain(|_, c| p.tracks.contains_key(&c.track));
    for c in p.clips.values() {
        if p.tracks[&c.track].role != "drums" {
            for n in p.contents.get_mut(&c.content).unwrap().notes.values_mut() {
                n.key = (i32::from(n.key) + shift).clamp(0, 127) as u8;
            }
        }
    }
    p.validate()?;
    Ok(p)
}
pub fn produce(root: &Path, mut recipe: Value) -> Result<Value> {
    let p = study(&recipe)?;
    let mut out = json!({"engine":MODEL,"tracks":p.tracks.values().map(|t|&t.role).collect::<Vec<_>>(),
        "sections":p.sections,"chords":p.chords,"key":p.keys,"length":p.length});
    if recipe["workflow"] == "generate" {
        let pcm = engine::render(&p, root, false)?.master;
        recipe["asset"] = json!(pcm_hash(p.sample_rate, &pcm).to_string());
        recipe["frames"] = json!(pcm.len());
        out["measurements"] = audio::measure(p.sample_rate, &pcm);
    } else {
        out["notes"] = json!(
            p.clips
                .values()
                .map(|c| p.contents[&c.content].notes.len())
                .sum::<usize>()
        );
    }
    out["recipe"] = recipe;
    Ok(out)
}
pub fn prepare(s: &Store, r: &Value) -> Result<(Project, Value)> {
    let mut p = s.project.clone();
    let suffix = digest(json!([s.entries.last().unwrap().checksum, r]));
    let tag = &suffix[..12];
    let mut contents = vec![];
    let mut assets = vec![];
    let at = r["at"].as_i64().ok_or_else(|| bad("Missing start"))?;
    let study = study(r)?;
    if r["workflow"] == "compose" {
        for (i, c) in study.clips.values().enumerate() {
            let mut t = study.tracks[&c.track].clone();
            let key = format!("{tag}_{i}");
            let track = format!("trk_{key}");
            let content = format!("cnt_{key}");
            let dev = format!("dev_{key}");
            let device = study.devices[&t.chain[0]].clone();
            t.chain = vec![dev.clone()];
            t.order = format!("z{key}");
            t.name = format!("Draft · {}", t.role);
            contents.push(content.clone());
            if p.tracks.insert(track.clone(), t).is_some()
                || p.devices.insert(dev, device).is_some()
                || p.contents
                    .insert(content.clone(), study.contents[&c.content].clone())
                    .is_some()
                || p.clips
                    .insert(
                        format!("clp_{key}"),
                        Clip {
                            track,
                            content,
                            at,
                            ..c.clone()
                        },
                    )
                    .is_some()
            {
                return Err(bad("Draft ID already in use"));
            }
        }
    } else {
        let id = r["asset"]
            .as_str()
            .ok_or_else(|| bad("Missing audio hash"))?
            .to_owned();
        let frames = r["frames"].as_u64().ok_or_else(|| bad("Missing frames"))? as usize;
        let name = format!("Generated · {}", r["role"].as_str().unwrap_or_default());
        let track = format!("trk_{tag}");
        let content = format!("cnt_{tag}");
        contents.push(content.clone());
        assets.push(id.clone());
        p.assets.entry(id.clone()).or_insert_with(|| Asset {
            name: name.clone(),
            rate: p.sample_rate,
            frames,
            tags: vec!["generated".into()],
            licence: "native procedural".into(),
            ..Default::default()
        });
        if p.tracks
            .insert(
                track.clone(),
                Track {
                    name,
                    kind: "audio".into(),
                    order: format!("z{tag}"),
                    ..Default::default()
                },
            )
            .is_some()
            || p.contents
                .insert(
                    content.clone(),
                    Content {
                        asset: Some(id),
                        ..Default::default()
                    },
                )
                .is_some()
            || p.clips
                .insert(
                    format!("clp_{tag}"),
                    Clip {
                        track,
                        content,
                        at,
                        length: study.length,
                        ..Default::default()
                    },
                )
                .is_some()
        {
            return Err(bad("Take ID already in use"));
        }
    }
    let mut origin = json!({"kind":"generated","model":MODEL,"author":"Alujo","licence":"native procedural",
        "seed":r["seed"],"assets":assets,"contents":contents,"parents":[]});
    if let Some(prompt) = r.get("prompt") {
        origin["prompt"] = prompt.clone()
    }
    if p.origins.insert(format!("ori_{tag}"), origin).is_some() {
        return Err(bad("Origin already exists"));
    }
    Ok((
        p,
        json!({"op":format!("production.{}",r["workflow"].as_str().unwrap_or_default()),"version":1,"recipe":r}),
    ))
}
pub fn materialize(s: &Store, r: &Value) -> Result<()> {
    let mut p = study(r)?;
    let pcm: Vec<Stereo> = engine::render(&p, &s.root, false)?.master;
    if r["asset"] != pcm_hash(p.sample_rate, &pcm).to_string() || r["frames"] != pcm.len() {
        return Err(Error::new(
            "E_VERIFY",
            "generation",
            "Rendered audio changed since review",
        ));
    }
    formats::stage_pcm(&s.root, &mut p, "Generated take".into(), &pcm)?;
    Ok(())
}

pub fn analyze(root: &Path, id: &str, asset: &Asset, rights: &str) -> Result<Value> {
    let path = root.join("assets").join(format!("{id}.wav"));
    if path.is_symlink()
        || path.canonicalize()?
            != root
                .canonicalize()?
                .join("assets")
                .join(format!("{id}.wav"))
    {
        return Err(bad("Expected local project audio"));
    }
    let (rate, pcm) = audio::read(&path)?;
    if rate != asset.rate || pcm.len() != asset.frames || pcm_hash(rate, &pcm).to_string() != id {
        return Err(Error::new(
            "E_VERIFY",
            "asset",
            "Audio no longer matches the registered hash",
        ));
    }
    let onsets = audio::warp::onsets(&pcm, rate);
    let tempo = audio::warp::tempo_guesses(&onsets, rate);
    Ok(
        json!({"stage":"timing","rights":rights,"asset":id,"sample_rate":rate,"frames":pcm.len(),
        "measurements":audio::measure(rate,&pcm),"onset_count":onsets.len(),
        "onsets_frames":onsets.iter().take(2048).collect::<Vec<_>>(),"tempo_bpm_and_anchor_frame":tempo,
        "requires_grid_confirmation":true,"separation":false,"transcription":false}),
    )
}
