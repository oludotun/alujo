//! Read only our own mono session files. Recover the common physical prefix even
//! if the writer was interrupted while patching one of the RF64 length fields.
use super::disk::Manifest;
use alujo_studio::{Error, Result, audio, formats, model::*, store::Store};
use alujo_time::{Frame, Tick};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::Path,
};
fn bad(msg: impl ToString) -> Error {
    Error::new("E_RECORD", "recording", msg)
}

#[derive(Deserialize)]
struct Header {
    version: u32,
    rate: u32,
    inputs: Vec<usize>,
    device: String,
}
#[derive(Debug, Clone)]
pub struct Session {
    pub id: String,
    pub device: String,
    pub period: u64,
    pub alignment: Option<super::Alignment>,
    pub punch: Option<[u64; 3]>,
    pub routes: Vec<String>,
    pub latency: u64,
    pub rate: u32,
    pub inputs: Vec<usize>,
    pub frames: u64,
    pub interrupted: bool,
    pub warning: String,
    pub timing_valid: bool,
    /// Identifies the specific recovery choices shown by the take inspector.
    pub recovery: Option<String>,
    pub peaks: Vec<f32>,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Placement {
    pub at: i64,
    pub latency: i64,
    pub offset: i64,
    pub preroll: u64,
    pub length: u64,
    pub loops: bool,
    pub tracks: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
}
impl Placement {
    pub fn follow(
        &mut self,
        alignment: &super::Alignment,
        map: &alujo_time::TempoMap,
        frames: u64,
        split: bool,
    ) -> bool {
        let mut frame = alignment.frame;
        if !(-192000..=1_000_000_000_000).contains(&frame)
            || !(0..=1_920_000).contains(&self.latency)
        {
            return false;
        }
        let mut skip = 0;
        let mut length = 0;
        if split {
            let Some([lo, hi]) = alignment.cycle else {
                return false;
            };
            if lo < 0 || hi <= lo || hi > 1_000_000_000_000 || !(lo..hi).contains(&frame) {
                return false;
            }
            // Retain the partial pass in the file. Begin the comp at the next
            // loop boundary after compensating the measured round trip.
            let period = hi - lo;
            skip = (lo - frame + self.latency).rem_euclid(period) as u64;
            length = period as u64;
            if skip + length > frames {
                return false;
            }
            frame = lo + self.latency;
        }
        let tick = map.tick_at(Frame(frame.max(0))).0.max(0);
        if tick > 2_000_000_000 {
            return false;
        }
        self.at = tick;
        self.offset = frame - map.frame_at(Tick(tick)).0;
        self.preroll = skip;
        self.length = length;
        self.loops = split;
        true
    }
}
struct Source {
    info: Session,
    _lock: Option<File>,
    files: Vec<Channel>,
    stopped: bool,
}
struct Channel {
    file: File,
    proof: Option<(u64, String)>,
}
#[derive(Deserialize, Default)]
struct Timing {
    period: u64,
    input_latency: u64,
    alignment: Option<super::Alignment>,
    punch: Option<[u64; 3]>,
    routes: Vec<String>,
}
impl Timing {
    fn valid(&self, header: &Header, frames: u64) -> bool {
        let limit = u64::from(header.rate) * 10;
        self.period <= limit
            && self.input_latency <= limit
            && (self.routes.is_empty() || self.routes.len() == header.inputs.len())
            && self.alignment.as_ref().is_none_or(|a| {
                (0..=limit as i64).contains(&a.output_latency)
                    && (-192000..=1_000_000_000_000).contains(&a.frame)
                    && a.cycle
                        .is_none_or(|[lo, hi]| lo >= 0 && hi > lo && hi <= 1_000_000_000_000)
            })
            && self.punch.is_none_or(|[tick, head, length]| {
                tick <= 2_000_000_000 && head < frames && length <= frames - head
            })
    }
}
fn metadata(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    checked(path)?.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(bad("Oversized recording metadata"));
    }
    Ok(bytes)
}
fn channel(path: &Path, expected: &[u8]) -> Result<(File, u64)> {
    let mut file = checked(path)?;
    let mut head = [0; 80];
    file.read_exact(&mut head)?;
    if head[..20] != expected[..20] || head[44..] != expected[44..] {
        return Err(bad("Unexpected take format"));
    }
    let bytes = file.metadata()?.len().saturating_sub(80);
    if bytes < 4 {
        return Err(bad("No complete frames"));
    }
    Ok((file, bytes))
}
fn checked(path: &Path) -> Result<File> {
    if path.is_symlink() || !path.is_file() {
        return Err(bad("Missing or linked session file"));
    }
    Ok(File::open(path)?)
}
fn load(root: &Path, id: &str) -> Result<Source> {
    if id.len() != 21 || !id.starts_with("take-") || !id[5..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(bad("Invalid session ID"));
    }
    let parent = root.join("recording");
    let dir = parent.join(id);
    if parent.is_symlink() || dir.is_symlink() || !dir.is_dir() {
        return Err(bad("Invalid recording directory"));
    }
    let lock = if dir.join("writer.lock").exists() {
        let f = checked(&dir.join("writer.lock"))?;
        f.try_lock().map_err(|_| bad("Recording still active"))?;
        Some(f)
    } else {
        None
    };
    let header = metadata(&dir.join("session.json"))?;
    let h: Header = serde_json::from_slice(&header)?;
    if !matches!(h.version, 1 | 2)
        || !(1..=32).contains(&h.inputs.len())
        || h.inputs
            .iter()
            .enumerate()
            .any(|(i, c)| !(1..=65535).contains(c) || h.inputs[..i].contains(c))
    {
        return Err(bad("Invalid input list or version"));
    }
    let mut expected = vec![];
    audio::take_header(&mut expected, h.rate, 0)?;
    let session_hash = blake3::hash(&header).to_string();
    let manifest = |bytes: &[u8]| {
        serde_json::from_slice::<Manifest>(bytes).ok().filter(|m| {
            m.session_blake3 == session_hash && m.pcm_blake3.len() == h.inputs.len() && m.frames > 0
        })
    };
    let result_bytes = metadata(&dir.join("result.json")).unwrap_or_default();
    let checkpoint_bytes = metadata(&dir.join("checkpoint.json")).unwrap_or_default();
    let result = manifest(&result_bytes);
    let checkpoint = manifest(&checkpoint_bytes);
    let legacy = (h.version == 1)
        .then(|| serde_json::from_slice::<Value>(&result_bytes).ok())
        .flatten();
    let declared = result
        .as_ref()
        .map(|m| m.frames)
        .or_else(|| legacy.as_ref()?.get("frames")?.as_u64().filter(|n| *n > 0));
    let issue = result
        .as_ref()
        .and_then(|m| m.error.as_deref())
        .or_else(|| legacy.as_ref()?.get("error")?.as_str());
    let mut warnings = Vec::new();
    if let Some(problem) = issue {
        warnings.push(problem.to_owned());
    }
    if h.version == 1 {
        warnings.push("Legacy take. Audio has no capture checksum.".into());
    } else if result.is_none() {
        warnings.push(
            if dir.join("result.json").exists() {
                "Damaged final manifest. Review the recoverable audio."
            } else {
                "Interrupted recording. No final manifest."
            }
            .into(),
        );
    }
    let mut files = vec![];
    let mut inputs = vec![];
    let mut indices = vec![];
    let mut lengths = vec![];
    for (index, &ch) in h.inputs.iter().enumerate() {
        let path = dir.join(format!("input-{ch:02}.wav"));
        let Ok((file, bytes)) = channel(&path, &expected) else {
            warnings.push(format!(
                "Input {ch} missing or unreadable. Excluded from placement."
            ));
            continue;
        };
        let digest = |m: &Manifest| {
            let hash = blake3::Hash::from_hex(m.pcm_blake3[index].as_str()?).ok()?;
            Some((m.frames, hash.to_string()))
        };
        if result.as_ref().is_some_and(|m| digest(m).is_none()) {
            warnings.push(format!("Input {ch} has a damaged final checksum."));
        }
        let proof = result
            .iter()
            .chain(&checkpoint)
            .filter(|m| m.frames <= bytes / 4)
            .find_map(digest);
        files.push(Channel { file, proof });
        inputs.push(ch);
        indices.push(index);
        lengths.push(bytes);
    }
    let physical = lengths.iter().min().copied().unwrap_or(0) / 4;
    let frames = physical.min(declared.unwrap_or(physical));
    let interrupted = declared != Some(frames) || lengths.iter().any(|&b| b != frames * 4);
    if frames == 0 {
        warnings.push("No usable inputs. Restore the original files before placement.".into());
    } else if interrupted {
        warnings.push(format!("Recovering {frames} common complete frames."));
    }
    let covered = files
        .iter()
        .map(|f| f.proof.as_ref().map_or(0, |p| p.0))
        .min()
        .unwrap_or(0)
        .min(frames);
    if h.version == 2 && covered < frames {
        warnings.push(format!(
            "Audio from frame {covered} lacks a matching checksum on one or more inputs."
        ));
    }
    let timing_path = dir.join("timing.json");
    let raw = metadata(&timing_path).unwrap_or_default();
    let timing_hash = blake3::hash(&raw).to_string();
    let timing = serde_json::from_slice::<Timing>(&raw)
        .ok()
        .filter(|t| t.valid(&h, frames))
        .filter(|_| {
            result
                .as_ref()
                .is_none_or(|m| m.timing_blake3.as_ref() == Some(&timing_hash))
        });
    let timing_valid = timing.is_some();
    if !timing_valid {
        warnings.push(
            if timing_path.exists() {
                "Timing metadata damaged or changed. Set placement and latency manually."
            } else {
                "Timing metadata missing. Set placement and latency manually."
            }
            .into(),
        );
    }
    let timing = timing.unwrap_or_default();
    let routes = indices
        .iter()
        .map(|&i| timing.routes.get(i).cloned().unwrap_or_default())
        .collect();
    let warning = warnings.join(" ");
    let recovery = (!warning.is_empty()).then(|| {
        // A stale inspector must not approve a different set of surviving inputs.
        let review = json!([
            id,
            session_hash,
            inputs,
            lengths,
            frames,
            timing_hash,
            warning,
            blake3::hash(&result_bytes).to_string(),
            blake3::hash(&checkpoint_bytes).to_string()
        ]);
        blake3::hash(review.to_string().as_bytes()).to_string()
    });
    Ok(Source {
        info: Session {
            id: id.into(),
            device: h.device,
            alignment: timing.alignment,
            punch: timing.punch,
            routes,
            period: timing.period,
            latency: timing.input_latency,
            inputs,
            rate: h.rate,
            frames,
            interrupted,
            warning,
            timing_valid,
            recovery,
            peaks: vec![],
        },
        files,
        stopped: interrupted || issue.is_some(),
        _lock: lock,
    })
}
fn read(
    channel: &mut Channel,
    start: u64,
    n: usize,
    hash: Option<&mut blake3::Hasher>,
) -> Result<Vec<[f32; 2]>> {
    let file = &mut channel.file;
    file.seek(SeekFrom::Start(80 + 4 * start))?;
    let mut bytes = vec![0; 4 * n];
    file.read_exact(&mut bytes)?;
    if let (Some(hash), Some((end, _))) = (hash, &channel.proof) {
        let count = end.saturating_sub(start).min(n as u64) as usize;
        hash.update(&bytes[..count * 4]);
    }
    bytes
        .chunks_exact(4)
        .map(|b| {
            let x = f32::from_le_bytes(b.try_into().unwrap());
            if x.is_finite() {
                Ok([x; 2])
            } else {
                Err(bad("Non-finite recorded audio"))
            }
        })
        .collect()
}
pub fn list(root: &Path) -> Vec<Session> {
    let Ok(entries) = fs::read_dir(root.join("recording")) else {
        return vec![];
    };
    let mut out = vec![];
    for entry in entries.flatten() {
        let Ok(mut s) = load(root, &entry.file_name().to_string_lossy()) else {
            continue;
        };
        if s.files.is_empty() {
            out.push(s.info);
            continue;
        }
        for i in 0..96 {
            let start = s.info.frames / 96 * i + s.info.frames % 96 * i / 96;
            let Ok(block) = read(
                &mut s.files[0],
                start,
                (s.info.frames - start).min(256) as usize,
                None,
            ) else {
                break;
            };
            s.info
                .peaks
                .push(block.iter().map(|x| x[0].abs()).fold(0f32, f32::max));
        }
        out.push(s.info);
    }
    out.sort_by_key(|s| (s.recovery.is_none(), s.id.clone()));
    out
}
/// Reversible removal from the recovery list. Never erase source material.
pub fn archive(root: &Path, id: &str) -> Result<()> {
    let source = load(root, id)?;
    let parent = root.join("recording");
    let dest = parent.join(format!("archived-{id}"));
    if dest.try_exists()? {
        return Err(bad("Archive already exists"));
    }
    drop(source);
    fs::rename(parent.join(id), dest)?;
    Ok(())
}

pub fn commit(store: &mut Store, id: &str, pos: Placement, base: u64) -> Result<Value> {
    if base != store.revision() {
        return Err(Error::new(
            "E_CONFLICT",
            "base",
            "Review changes before placing the take",
        ));
    }
    let mut source = load(&store.root, id)?;
    let info = &source.info;
    let mut p = store.project.clone();
    let origin = format!("ori_{}", &id[5..]);
    if p.origins.contains_key(&origin) {
        return Err(bad("Take already committed"));
    }
    if pos.recovery != info.recovery {
        return Err(bad(format!(
            "Refresh and confirm recovery before placement. {}",
            info.warning
        )));
    }
    if p.sample_rate != info.rate
        || !(0..=2_000_000_000).contains(&pos.at)
        || !(0..=i64::from(info.rate) * 10).contains(&pos.latency)
        || pos.offset.unsigned_abs() > u64::from(info.rate) * 10
        || pos.preroll >= info.frames
        || pos.length > info.frames
        || (!pos.tracks.is_empty() && pos.tracks.len() != info.inputs.len())
    {
        return Err(bad("Check project rate, placement and punch range"));
    }
    let map = p.tempo_map()?;
    let at = map.frame_at(Tick(pos.at)).0 + pos.offset - pos.latency;
    let skip = pos.preroll + (-at).max(0) as u64;
    let total = info.frames - pos.preroll;
    let period = if pos.length == 0 {
        total
    } else {
        pos.length.min(total)
    };
    let passes = if pos.loops { total.div_ceil(period) } else { 1 };
    if passes > 1024 || skip - pos.preroll >= period || passes * info.inputs.len() as u64 > 8192 {
        return Err(bad("Take outside project or too many passes"));
    }
    let mut tracks = vec![];
    let mut clips = vec![];
    let key = |prefix: &str, tag: String| {
        format!(
            "{prefix}_{}",
            &blake3::hash(format!("{id}/{tag}").as_bytes()).to_hex()[..20]
        )
    };
    for (i, (&ch, file)) in info.inputs.iter().zip(&mut source.files).enumerate() {
        let name = format!("Input {ch}");
        let track = pos
            .tracks
            .get(i)
            .filter(|t| !t.is_empty())
            .cloned()
            .unwrap_or_else(|| key("trk", ch.to_string()));
        if pos.tracks.get(i).is_some_and(|t| !t.is_empty()) {
            if p.tracks.get(&track).is_none_or(|t| t.kind != "audio") || tracks.contains(&track) {
                return Err(bad("Choose distinct audio tracks"));
            }
        } else {
            let t = Track {
                name: name.clone(),
                kind: "audio".into(),
                role: "audio".into(),
                order: format!("{:05}", p.tracks.len()),
                ..Default::default()
            };
            if p.tracks.insert(track.clone(), t).is_some() {
                return Err(bad("Track collision"));
            }
        }
        tracks.push(track.clone());
        // Store the entire source in bounded assets so pre-roll can be restored.
        let mut hash = blake3::Hasher::new();
        let mut start = 0;
        while start < info.frames {
            let n = (info.frames - start).min(4_194_304) as usize;
            let pcm = read(file, start, n, Some(&mut hash))?;
            if start + n as u64 == info.frames
                && let Some((end, expected)) = &file.proof
            {
                // An intact longer input may cover more than the common prefix.
                let rest = end.saturating_sub(info.frames) * 4;
                if std::io::copy(&mut (&mut file.file).take(rest), &mut hash)? != rest
                    || hash.finalize().to_hex().as_str() != expected
                {
                    return Err(Error::new(
                        "E_VERIFY",
                        "recording",
                        format!("Input {ch} checksum mismatch. Raw files preserved."),
                    ));
                }
            }
            let asset = formats::stage_pcm(&store.root, &mut p, name.clone(), &pcm)?;
            let boundary = start + n as u64;
            for pass in 0..passes {
                let first = skip + pass * period;
                let a = first.max(start);
                let b = (pos.preroll + (pass + 1) * period).min(boundary);
                if a >= b {
                    continue;
                }
                let tag = format!("{ch}/{pass}/{start}");
                let content = key("cnt", tag.clone());
                let data = Content {
                    asset: Some(asset.clone()),
                    start_frame: (a - start) as usize,
                    end_frame: Some((b - start) as usize),
                    ..Default::default()
                };
                if p.contents.insert(content.clone(), data).is_some() {
                    return Err(bad("Content collision"));
                }
                let head = at.max(0) + (a - first) as i64;
                let tail = head + (b - a) as i64;
                let mut tick = map.tick_at(Frame(head)).0.max(0);
                while tick > 0 && map.frame_at(Tick(tick)).0 > head {
                    tick -= 1;
                }
                let mut end = map.tick_at(Frame(tail)).0;
                if map.frame_at(Tick(end)).0 < tail {
                    end += 1;
                }
                let edit = AudioEdit {
                    delay: (head - map.frame_at(Tick(tick)).0) as u32,
                    group: id.into(),
                    take: pass as u32 + 1,
                    lane: passes > 1,
                    ..Default::default()
                };
                let clip = Clip {
                    track: track.clone(),
                    content,
                    at: tick,
                    length: (end - tick).max(1),
                    mute: passes > 1,
                    name: format!("{name} · take {}", pass + 1),
                    audio: Some(edit),
                    ..Default::default()
                };
                let cid = key("clp", tag.clone());
                clips.push(cid.clone());
                if p.clips.insert(cid, clip.clone()).is_some() {
                    return Err(bad("Clip collision"));
                }
                if passes > 1 && pass == 0 {
                    let mut main = clip;
                    main.mute = false;
                    main.audio.as_mut().unwrap().lane = false;
                    let cid = key("clp", format!("main/{tag}"));
                    clips.push(cid.clone());
                    if p.clips.insert(cid, main).is_some() {
                        return Err(bad("Comp collision"));
                    }
                }
            }
            start = boundary;
        }
    }
    // A failed writer never resumes after a gap. Preserve the exact first
    // unavailable source frame and flag its tick on the timeline if visible.
    let stopped = source.stopped;
    if stopped && (pos.loops || total <= period) {
        let tail = at + (total - (passes - 1) * period) as i64;
        if tail > 0 {
            let marker = Marker {
                name: format!(
                    "Input stopped · pass {passes} · source frame {}",
                    info.frames
                ),
                at: map.tick_at(Frame(tail)).0,
            };
            if p.markers
                .insert(key("mrk", "stop".into()), marker)
                .is_some()
            {
                return Err(bad("Marker collision"));
            }
        }
    }
    let contents: std::collections::BTreeSet<_> =
        clips.iter().map(|id| p.clips[id].content.clone()).collect();
    let assets: std::collections::BTreeSet<_> = contents
        .iter()
        .filter_map(|id| p.contents[id].asset.clone())
        .collect();
    let report = json!({"assets":assets,"contents":contents,"author":"desktop","parents":[],"contains_original_recording":true,"first_unavailable_frame":stopped.then_some(info.frames),"kind":"recording","session":id,"frames":info.frames,"inputs":info.inputs,"tracks":tracks,"clips":clips,
        "interrupted":info.interrupted,"warning":info.warning,"placement":pos,"passes":passes});
    p.origins.insert(origin, report.clone());
    store.recorded(p, report)
}
