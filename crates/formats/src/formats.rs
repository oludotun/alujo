//! Note text, local project imports and Standard MIDI File export.
mod cache;
pub mod media;
mod midi;
mod notes;
mod sf2;
mod sfz;
pub use cache::collect;

/// Stage verified local PCM without retaining a second copy of the raw take.
pub fn stage_pcm(root: &Path, p: &mut Project, name: String, pcm: &[Stereo]) -> Result<String> {
    if pcm.is_empty()
        || pcm.len() > 64 * 1024 * 1024 - 16
        || pcm.iter().flatten().any(|x| !x.is_finite())
    {
        return Err(Error::new("E_RANGE", "pcm", "Invalid PCM length or sample"));
    }
    let rate = p.sample_rate;
    let hash = pcm_hash(rate, pcm).to_string();
    cache::store(root, None, &hash, rate, pcm)?;
    p.assets.entry(hash.clone()).or_insert_with(|| Asset {
        name,
        frames: pcm.len(),
        rate,
        tags: vec!["recording".into()],
        ..Default::default()
    });
    Ok(hash)
}
pub use midi::midi;
pub use notes::{parse_notes, print_notes};

use crate::{Error, Result, audio, model::*};
use alujo_dsp::{Stereo, pcm_hash};
use alujo_time::Frame;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Default)]
struct Report {
    ignored: Map<usize>,
    tracks: Vec<String>,
    clips: Vec<String>,
    assets: Vec<String>,
    regions: usize,
}

impl Report {
    fn skip(&mut self, name: &str) {
        *self.ignored.entry(name.to_owned()).or_default() += 1;
    }
}

struct Import<'a> {
    root: &'a Path,
    cache: Option<&'a Path>,
    project: &'a mut Project,
    original: String,
    serial: u64,
    report: Report,
    cached: std::collections::BTreeMap<PathBuf, Sample>,
}

#[derive(Clone)]
struct Sample {
    hash: String,
    source_rate: u32,
    frames: usize,
}

impl Sample {
    fn bind(&self, region: &mut Region, rate: u32) -> Result<()> {
        let scale = |i: usize| {
            ((i as u128 * rate as u128 + self.source_rate as u128 / 2) / self.source_rate as u128)
                .min(usize::MAX as u128) as usize
        };
        region.asset.clone_from(&self.hash);
        region.start = scale(region.start);
        region.end = region.end.map(scale);
        region.loop_start = region.loop_start.map(scale);
        region.loop_end = region.loop_end.map(scale);
        let end = region.end.unwrap_or(self.frames);
        if region.loop_start.is_some() && region.loop_end.is_none() {
            region.loop_end = Some(end);
        }
        if region.start >= end
            || end > self.frames
            || match (region.loop_start, region.loop_end) {
                (Some(a), Some(b)) => a < region.start || b <= a || b > end,
                (None, None) => false,
                _ => true,
            }
        {
            return Err(Error::new(
                "E_RANGE",
                "sample",
                "Playback or loop bounds outside sample",
            ));
        }
        Ok(())
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn label(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    let file = fs::File::open(path)
        .map_err(|e| Error::new("E_ASSET_MISSING", &path.to_string_lossy(), e))?;
    if !file.metadata()?.is_file() {
        return Err(Error::new("E_SCHEMA", "file", "Expected a regular file"));
    }
    file.take(limit + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        return Err(Error::new(
            "E_RANGE",
            "file",
            "Input exceeds the file size limit",
        ));
    }
    Ok(buf)
}

fn directory(root: &Path, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    fs::create_dir_all(&path)?;
    if !path.canonicalize()?.starts_with(root.canonicalize()?) || path.is_symlink() {
        return Err(Error::new(
            "E_PERMISSION",
            name,
            "Expected a local project directory",
        ));
    }
    Ok(path)
}

fn original(root: &Path, bytes: &[u8], ext: &str) -> Result<String> {
    let tag = blake3::hash(bytes);
    let name = format!("{tag}.{ext}");
    let dir = directory(root, "originals")?;
    let path = dir.join(&name);
    if path.exists() {
        if path.is_symlink() || blake3::hash(&read_limited(&path, bytes.len() as u64)?) != tag {
            return Err(Error::new(
                "E_CONFLICT",
                "originals",
                "Existing original has changed",
            ));
        }
    } else {
        let temp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(temp, path)?;
    }
    Ok(format!("originals/{name}"))
}

impl Import<'_> {
    fn id(&mut self, prefix: &str) -> String {
        loop {
            self.serial += 1;
            let key = format!(
                "{}:{}:{}:{prefix}:{}",
                self.project.id,
                self.original,
                self.project.origins.len(),
                self.serial
            );
            let id = format!("{prefix}_{}", &blake3::hash(key.as_bytes()).to_hex()[..20]);
            let p = &self.project;
            let exists = match prefix {
                "trk" => p.tracks.contains_key(&id),
                "clp" => p.clips.contains_key(&id),
                "dev" => p.devices.contains_key(&id),
                "cnt" => p.contents.contains_key(&id),
                "mrk" => p.markers.contains_key(&id),
                "ori" => p.origins.contains_key(&id),
                _ => false,
            };
            if !exists {
                return id;
            }
        }
    }
    fn track(&mut self, name: &str, device: Option<Device>, role: &str) -> String {
        let key = self.id("trk");
        let mut t = Track {
            name: name.into(),
            role: role.into(),
            order: format!("{:05}", self.project.tracks.len()),
            ..Default::default()
        };
        if let Some(d) = device {
            let id = self.id("dev");
            self.report.regions += d.regions.len();
            self.project.devices.insert(id.clone(), d);
            t.chain.push(id);
        } else {
            t.kind = "audio".into();
        }
        self.project.tracks.insert(key.clone(), t);
        self.report.tracks.push(key.clone());
        key
    }
    fn clip(&mut self, track: String, content: Content, length: i64) {
        let key = self.id("clp");
        let id = self.id("cnt");
        self.project.contents.insert(id.clone(), content);
        self.project.clips.insert(
            key.clone(),
            Clip {
                track,
                content: id,
                length,
                ..Default::default()
            },
        );
        self.report.clips.push(key);
    }
    fn sample(
        &mut self,
        name: String,
        original: String,
        source_rate: u32,
        pcm: Vec<Stereo>,
    ) -> Result<Sample> {
        let rate = self.project.sample_rate;
        if !(8000..=384000).contains(&source_rate)
            || pcm.is_empty()
            || (pcm.len() as u64 * u64::from(rate)) / u64::from(source_rate) > 64 * 1024 * 1024
        {
            return Err(Error::new(
                "E_RANGE",
                "sample",
                "Empty, oversized or unsupported sample rate",
            ));
        }
        let pcm = if source_rate == rate {
            pcm
        } else {
            audio::resample(&pcm, source_rate, rate)
        };
        if pcm.is_empty() || !pcm.iter().flatten().all(|v| v.is_finite()) {
            return Err(Error::new(
                "E_RANGE",
                "sample",
                "No finite audio after resampling",
            ));
        }
        let frames = pcm.len();
        let hash = pcm_hash(rate, &pcm).to_string();
        cache::store(self.root, self.cache, &hash, rate, &pcm)?;
        let info = Asset {
            name,
            frames,
            rate,
            original,
            tags: vec!["sample".into()],
            ..Default::default()
        };
        self.project.assets.entry(hash.clone()).or_insert(info);
        self.report.assets.push(hash.clone());
        Ok(Sample {
            hash,
            source_rate,
            frames,
        })
    }
    fn local_sample(&mut self, path: &Path) -> Result<Sample> {
        if let Some(s) = self.cached.get(path) {
            return Ok(s.clone());
        }
        let ext = extension(path);
        if !matches!(
            ext.as_str(),
            "wav" | "wave" | "rf64" | "aif" | "aiff" | "flac" | "mp3" | "ogg"
        ) {
            return Err(Error::new(
                "E_SCHEMA",
                "sample",
                "Unsupported audio extension",
            ));
        }
        let (rate, pcm) = audio::read(path)?;
        let source = original(self.root, &read_limited(path, 512 * 1024 * 1024)?, &ext)?;
        let sample = self.sample(label(path), source, rate, pcm)?;
        self.cached.insert(path.to_owned(), sample.clone());
        Ok(sample)
    }
}

/// All project changes are staged on a clone, including metadata and references.
/// Content-addressed objects may remain unreferenced after a rejected import.
pub fn import(root: &Path, project: &mut Project, path: &Path) -> Result<Value> {
    import_with_cache(root, project, path, cache::location().as_deref())
}

fn import_with_cache(
    root: &Path,
    project: &mut Project,
    path: &Path,
    cache: Option<&Path>,
) -> Result<Value> {
    let ext = extension(path);
    let limit = match ext.as_str() {
        "sfz" => 8 * 1024 * 1024,
        "mid" | "midi" => 32 * 1024 * 1024,
        "sf2" => 512 * 1024 * 1024,
        "wav" | "wave" | "rf64" | "aif" | "aiff" | "flac" | "mp3" | "ogg" => 512 * 1024 * 1024,
        _ => {
            return Err(Error::new(
                "E_SCHEMA",
                "file",
                "Expected audio, MIDI, SFZ or SF2",
            ));
        }
    };
    let bytes = read_limited(path, limit)?;
    let mut next = project.clone();
    let mut ctx = Import {
        root,
        cache,
        project: &mut next,
        original: original(root, &bytes, &ext)?,
        serial: 0,
        report: Report::default(),
        cached: Default::default(),
    };
    match ext.as_str() {
        "mid" | "midi" => midi::parse(&bytes, &mut ctx.report)?.apply(&mut ctx),
        "sfz" => sfz::load(&mut ctx, path, &bytes)?,
        "sf2" => sf2::load(&mut ctx, &bytes)?,
        _ => {
            drop(bytes);
            let (rate, pcm) = audio::read(path)?;
            let sample = ctx.sample(label(path), ctx.original.clone(), rate, pcm)?;
            let map = ctx.project.tempo_map()?;
            let mut end = map.tick_at(Frame(sample.frames as i64));
            if map.frame_at(end).0 < sample.frames as i64 {
                end.0 += 1;
            }
            let track = ctx.track(&label(path), None, "audio");
            ctx.clip(
                track,
                Content {
                    asset: Some(sample.hash),
                    ..Default::default()
                },
                end.0.max(1),
            );
        }
    }
    let origin = ctx.id("ori");
    ctx.report.assets.sort();
    ctx.report.assets.dedup();
    let contents: Vec<_> = ctx
        .report
        .clips
        .iter()
        .filter_map(|id| ctx.project.clips.get(id).map(|clip| clip.content.clone()))
        .collect();
    ctx.project.origins.insert(
        origin.clone(),
        json!({"kind":"import","original":ctx.original,
        "name":label(path),"assets":ctx.report.assets,"contents":contents,"clips":ctx.report.clips,
        "author":"import","parents":[],"contains_original_recording":!ctx.report.assets.is_empty(),"licence":"user supplied"}),
    );
    let report = json!({"format":ext,"original":ctx.original,"origin":origin,"tracks":ctx.report.tracks,
        "clips":ctx.report.clips,"assets":ctx.report.assets,"regions":ctx.report.regions,"ignored":ctx.report.ignored});
    next.validate()?;
    *project = next;
    Ok(report)
}

/// In-memory fuzz entry. Never resolves paths, writes assets or invokes a codec.
pub fn exercise_loaders(bytes: &[u8]) {
    let mut report = Report::default();
    let _ = midi::parse(bytes, &mut report);
    let _ = sf2::parse(bytes, &mut report);
    let _ = sfz::parse(bytes, &mut report);
    if let Ok(text) = std::str::from_utf8(bytes) {
        let _ = parse_notes(text, 4 * alujo_time::PPQ);
    }
}

#[cfg(test)]
mod fixtures;
