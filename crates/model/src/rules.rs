//! Project invariants are checked once per batch, including imports and replay.
use crate::{Error, Result, model::*};
use serde_json::Value;
use std::collections::BTreeSet;

pub fn canonical(mut v: Value) -> Value {
    match &mut v {
        Value::Object(m) => {
            for x in m.values_mut() {
                *x = canonical(x.take());
            }
        }
        Value::Array(a) => {
            for x in a.iter_mut() {
                *x = canonical(x.take());
            }
        }
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap();
            if f == 0. {
                return 0.into();
            }
            if f as i64 as f64 == f && (-9e15..9e15).contains(&f) {
                return (f as i64).into();
            }
        }
        _ => (),
    }
    v
}

pub fn digest(value: Value) -> String {
    blake3::hash(&serde_json::to_vec(&canonical(value)).expect("JSON value")).to_string()
}

pub fn valid_id(id: &str, prefix: &str) -> bool {
    id.starts_with(prefix)
        && (5..=28).contains(&id.len())
        && id.as_bytes()[3] == b'_'
        && id[4..]
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}
fn check(ok: bool, path: &str, message: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::new("E_RANGE", path, message))
    }
}
fn exists<T>(m: &Map<T>, id: &str, path: &str) -> Result<()> {
    if m.contains_key(id) {
        Ok(())
    } else {
        Err(Error::new("E_UNKNOWN_ID", path, id))
    }
}
fn span(at: i64, len: i64, id: &str) -> Result<()> {
    check(
        (0..=2_000_000_000).contains(&at) && (1..=2_000_000_000).contains(&len),
        id,
        "Invalid tick position or duration",
    )
}
fn control(points: &[Point], id: &str) -> Result<()> {
    check(
        !points.is_empty()
            && points.windows(2).all(|p| p[0].at < p[1].at)
            && points
                .iter()
                .all(|p| (0..=2_000_000_000).contains(&p.at) && (-1e6..=1e6).contains(&p.value)),
        id,
        "Use strictly increasing automation ticks and finite values",
    )
}
impl Project {
    /// Conservative dependency key. Excludes the cache itself, project identity,
    /// and annotations so copying a project preserves its frozen devices.
    pub fn freeze_key(&self) -> String {
        let mut source = self.clone();
        source.id.clear();
        source.name.clear();
        source.versions.clear();
        source.presets.clear();
        for d in source.devices.values_mut() {
            d.frozen = None;
        }
        source.hash()
    }
    pub fn hash(&self) -> String {
        let mut v = serde_json::to_value(self).expect("project");
        v.as_object_mut().unwrap().remove("comments");
        v.as_object_mut().unwrap().remove("pins");
        digest(v)
    }
    pub fn validate(&self) -> Result<()> {
        macro_rules! ids {($($field:ident:$prefix:literal),+)=>{$(
            for id in self.$field.keys(){
                if !valid_id(id,$prefix){return Err(Error::new("E_SCHEMA",id,concat!("Expected ",$prefix,"_ followed by 1–24 lowercase letters, digits or underscores")))}
            }
        )+}}
        ids!(tracks:"trk",clips:"clp",contents:"cnt",devices:"dev",sections:"sec",markers:"mrk",sends:"snd",lanes:"lan");
        for (id, pin) in &self.pins {
            check(
                valid_id(id, "cmt") && !pin.text.trim().is_empty() && pin.text.len() <= 4096,
                id,
                "Expected a comment ID and 1–4096 bytes of text",
            )?;
            let ok = match &pin.target {
                Anchor::Bar { bar, section } => {
                    (1..=1_000_000).contains(bar)
                        && section.as_ref().is_none_or(|s| valid_id(s, "sec"))
                }
                Anchor::Track { track } => valid_id(track, "trk"),
                Anchor::Note { clip, note } => valid_id(clip, "clp") && valid_id(note, "not"),
            };
            check(ok, id, "Invalid comment target")?;
        }
        check(valid_id(&self.id, "prj"), "id", "Invalid project ID")?;
        check(
            (8000..=192000).contains(&self.sample_rate),
            "sample_rate",
            "Choose 8000–192000 Hz",
        )?;
        check(
            matches!(self.pan_law.as_str(), "legacy" | "constant_power"),
            "pan_law",
            "Choose legacy or constant_power",
        )?;
        check(
            (0..=2_000_000_000).contains(&self.length),
            "length",
            "Invalid project length",
        )?;
        check(
            self.tracks.len() <= 512 && self.devices.len() <= 4096,
            "tracks",
            "Project exceeds headless rendering limits",
        )?;
        check(
            self.tempo.iter().all(|p| {
                (10.0..=999.).contains(&p.bpm.as_bpm()) && (0..=2_000_000_000).contains(&p.at)
            }),
            "tempo",
            "Tempo must be 10–999 bpm",
        )?;
        let warp_clock = self.tempo_map()?;
        check(
            self.meter.first().is_some_and(|m| m.at == 0)
                && self.meter.windows(2).all(|m| m[0].at < m[1].at)
                && self.meter.iter().all(|m| {
                    m.numerator > 0 && m.denominator.is_power_of_two() && m.denominator <= 64
                }),
            "meter",
            "Supply ordered meters starting at zero with power-of-two denominators",
        )?;
        check(
            self.keys.first().is_some_and(|k| k.at == 0)
                && self.keys.windows(2).all(|k| k[0].at < k[1].at)
                && self.keys.iter().all(|k| k.tonic < 12),
            "keys",
            "Supply ordered keys starting at zero with tonics 0–11",
        )?;
        for c in &self.chords {
            span(c.at, c.length, "chords")?;
            check(
                c.root < 12 && c.bass.is_none_or(|k| k < 12),
                "chords",
                "Root and bass use pitch classes 0–11",
            )?;
        }
        for (id, s) in &self.sections {
            span(s.at, s.length, id)?;
        }
        for (id, m) in &self.markers {
            span(m.at, 1, id)?;
        }
        for (id, c) in &self.clips {
            span(c.at, c.length, id)?;
            exists(&self.tracks, &c.track, id)?;
            exists(&self.contents, &c.content, id)?;
            if let Some(w) = &self.contents[&c.content].warp
                && !w.ticks.is_empty()
                && (0..=2_000_000_000).contains(&c.offset)
                && w.ticks.iter().all(|&t| (0..=2_000_000_000).contains(&t))
            {
                w.resolve(&warp_clock, c.at - c.offset)?;
            }
            if let Some(env) = &c.envelope_frames {
                let bounded = |v: i64| v.unsigned_abs() <= 1_000_000_000_000;
                check(
                    bounded(env.start)
                        && bounded(env.end)
                        && env.start <= 0
                        && env.end >= 0
                        && (0..=env.end - env.start).contains(&env.fade_in)
                        && (0..=env.end - env.start).contains(&env.fade_out)
                        && env.line.len() == c.audio.as_ref().map_or(0, |a| a.line.len())
                        && env.line.iter().copied().all(bounded)
                        && env.line.is_sorted(),
                    id,
                    "Invalid clip envelope frame positions",
                )?;
            }
            if let Some(a) = &c.audio {
                check(
                    a.shape < 4
                        && a.delay <= self.sample_rate
                        && a.group.len() <= 64
                        && a.fade_trim
                            .is_none_or(|t| t.iter().all(|n| (0..=2_000_000_000).contains(n)))
                        && a.line.len() <= 4096
                        && a.line.windows(2).all(|w| w[0].at < w[1].at)
                        && a.line.iter().all(|q| {
                            (-2_000_000_000..=2_000_000_000).contains(&q.at)
                                && (-144.0..=48.).contains(&q.value)
                        }),
                    id,
                    "Invalid clip envelope, group or alignment",
                )?;
            }
            check(
                (0..=2_000_000_000).contains(&c.offset)
                    && c.elapsed_frames
                        .is_none_or(|v| (0..=1_000_000_000_000).contains(&v))
                    && c.loop_ticks
                        .is_none_or(|t| t > 0 && t <= 2_000_000_000 && c.length / t <= 100_000)
                    && (-127..=127).contains(&c.transpose)
                    && (-144.0..=48.).contains(&c.gain_db)
                    && c.fade_in >= 0
                    && c.fade_out >= 0,
                id,
                "Invalid clip offset, loop, pitch, gain or fade",
            )?;
        }
        for (id, c) in &self.contents {
            if let Some(asset) = &c.asset {
                exists(&self.assets, asset, id)?;
            }
            if let Some(w) = &c.warp {
                let n = c
                    .asset
                    .as_ref()
                    .and_then(|k| self.assets.get(k))
                    .map_or(0, |v| v.frames);
                check(
                    matches!(w.mode.as_str(), "resample" | "beats" | "tones" | "full")
                        && (-2400..=2400).contains(&w.pitch_cents)
                        && (-1200..=1200).contains(&w.formant_cents)
                        && (w.ticks.is_empty()
                            || (w.ticks.len() == w.markers.len()
                                && w.ticks.first() == Some(&0)
                                && w.ticks.last().is_some_and(|&t| t <= 2_000_000_000)
                                && w.ticks.windows(2).all(|t| t[0] < t[1])))
                        && (2..=4096).contains(&w.markers.len())
                        && w.markers[0] == [0, 0]
                        && w.markers
                            .last()
                            .is_some_and(|m| m[0] == n && m[1] <= 67_108_864)
                        && w.markers
                            .windows(2)
                            .all(|m| m[0][0] < m[1][0] && m[0][1] < m[1][1]),
                    id,
                    "Expected increasing source and destination frames spanning the asset",
                )?;
            }
            for points in c.cc.values() {
                control(points, id)?;
            }
            for (key, n) in &c.notes {
                span(n.at, n.length, key)?;
                check(
                    valid_id(key, "not")
                        && n.key <= 127
                        && (0.0..=1.).contains(&n.velocity)
                        && (0.0..=1.).contains(&n.chance)
                        && (0.0..=1.).contains(&n.release_velocity)
                        && (-12000.0..=12000.).contains(&n.detune_cents),
                    key,
                    "Invalid note ID, pitch, velocity or probability",
                )?;
            }
        }
        for (hash, a) in &self.assets {
            check(
                hash.len() == 64
                    && hash.bytes().all(|b| b.is_ascii_hexdigit())
                    && a.rate == self.sample_rate,
                hash,
                "Invalid asset hash or rate",
            )?;
        }
        for (id, l) in &self.lanes {
            if !self.tracks.contains_key(&l.target) {
                exists(&self.devices, &l.target, id)?;
            }
            control(&l.points, id)?;
        }
        let mut deps: Map<BTreeSet<String>> = self
            .tracks
            .keys()
            .map(|k| (k.clone(), BTreeSet::new()))
            .collect();
        let mut owned = BTreeSet::new();
        for (id, t) in &self.tracks {
            check(
                matches!(
                    t.kind.as_str(),
                    "instrument" | "audio" | "group" | "return" | "midi"
                ) && (-144.0..=48.).contains(&t.gain_db)
                    && (-1.0..=1.).contains(&t.pan)
                    && (-1.0..=1.).contains(&t.pan_right)
                    && matches!(t.pan_mode.as_str(), "balance" | "stereo" | "dual")
                    && (2..=64).contains(&t.channels)
                    && t.channels.is_multiple_of(2),
                id,
                "Expected 1 to 32 stereo pairs, valid kind, gain and pan",
            )?;
            if let Some(k) = &t.parent {
                exists(&self.tracks, k, id)?;
            }
            if t.output != "master" {
                exists(&self.tracks, &t.output, id)?;
                deps.get_mut(id).unwrap().insert(t.output.clone());
            }
        }
        for (id, chain) in self
            .tracks
            .iter()
            .map(|(k, t)| (k.as_str(), &t.chain))
            .chain([("master", &self.master)])
        {
            for key in chain {
                exists(&self.devices, key, id)?;
                if !owned.insert(key) {
                    return Err(Error::new(
                        "E_IN_USE",
                        key,
                        "Device already belongs to a chain",
                    ));
                }
                let d = &self.devices[key];
                check(
                    matches!(
                        d.kind.as_str(),
                        "synth"
                            | "drums"
                            | "sampler"
                            | "eq"
                            | "filter"
                            | "compressor"
                            | "gate"
                            | "limiter"
                            | "delay"
                            | "reverb"
                            | "saturator"
                            | "plugin"
                            | "utility"
                    ),
                    key,
                    "Unknown device",
                )?;
                check(
                    (d.kind == "plugin") == d.plugin.is_some(),
                    key,
                    "Plugin identity must match device kind",
                )?;
                if let Some(info) = &d.plugin {
                    let hash = |s: &str| {
                        s.len() == 64
                            && s.bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    };
                    check(
                        matches!(info.format.as_str(), "clap" | "vst3")
                            && hash(&info.binary)
                            && info.state.as_deref().is_none_or(hash)
                            && !info.id.is_empty()
                            && info.id.len() <= 1024
                            && !info.id.contains('\0')
                            && !info.name.is_empty()
                            && info.name.len() <= 512
                            && info.bus < 32
                            && (!info.instrument
                                || id != "master"
                                    && (chain.first() == Some(key)
                                        || info.bus != 0
                                            && d.pins
                                                .as_ref()
                                                .is_some_and(|pins| pins.output != 0)))
                            && d.sidechain.is_none()
                            && d.regions.is_empty()
                            && d.params.len() <= 4096
                            && d.params.keys().all(|s| {
                                s.parse::<u32>()
                                    .is_ok_and(|v| v != u32::MAX && v.to_string() == *s)
                            }),
                        key,
                        "Invalid external effect metadata",
                    )?;
                }
                if let Some(pins) = &d.pins {
                    let pairs = self.tracks.get(id).map_or(1, |t| t.channels as u32 / 2);
                    check(
                        pins.input < pairs
                            && pins.output < pairs
                            && !matches!(d.kind.as_str(), "synth" | "drums" | "sampler"),
                        key,
                        "Invalid device pins",
                    )?;
                }
                if let Some(f) = &d.frozen {
                    check(
                        !matches!(d.kind.as_str(), "synth" | "drums" | "sampler")
                            && [&f.key, &f.pcm].iter().all(|s| {
                                s.len() == 64
                                    && s.bytes()
                                        .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
                            }),
                        key,
                        "Invalid freeze digest",
                    )?;
                }
                check(
                    if d.plugin.is_none() {
                        !d.buffered && d.latency == 0
                    } else {
                        d.latency <= 384000
                    },
                    key,
                    "Invalid plugin latency",
                )?;
                if d.plugin.is_some() {
                    let mut seen = BTreeSet::new();
                    for l in self.lanes.values().filter(|l| l.target == *key) {
                        check(
                            l.param
                                .parse::<u32>()
                                .is_ok_and(|v| v != u32::MAX && v.to_string() == l.param)
                                && seen.insert(&l.param)
                                && seen.len() <= 16
                                && !l.points.is_empty(),
                            key,
                            "Invalid plugin automation lane",
                        )?;
                    }
                }
                check(
                    d.params.values().all(|x| (-1e6..=1e6).contains(x)),
                    key,
                    "Device parameter outside supported bounds",
                )?;
                if let Some(k) = &d.sidechain {
                    exists(&self.tracks, k, key)?;
                    if let Some(edges) = deps.get_mut(k) {
                        edges.insert(id.to_string());
                    }
                }
                for r in &d.regions {
                    exists(&self.assets, &r.asset, key)?;
                    check(
                        r.lo <= r.hi
                            && r.hi <= 127
                            && r.root <= 127
                            && r.vel_lo <= r.vel_hi
                            && r.vel_hi <= 127
                            && r.start < self.assets[&r.asset].frames
                            && r.end.is_none_or(|end| {
                                end > r.start && end <= self.assets[&r.asset].frames
                            })
                            && match (r.loop_start, r.loop_end) {
                                (Some(a), Some(b)) => a < b && b <= self.assets[&r.asset].frames,
                                (None, None) => true,
                                _ => false,
                            },
                        key,
                        "Invalid sampler region",
                    )?;
                    if let Some(k) = &r.bus {
                        exists(&self.tracks, k, key)?;
                        if let Some(set) = deps.get_mut(id) {
                            set.insert(k.clone());
                        }
                    }
                }
            }
        }
        for (id, s) in &self.sends {
            exists(&self.tracks, &s.from, id)?;
            exists(&self.tracks, &s.to, id)?;
            check(
                (-144.0..=48.).contains(&s.gain_db),
                id,
                "Send gain outside supported range",
            )?;
            check(
                s.source_pair < self.tracks[&s.from].channels as u32 / 2
                    && s.target_pair < self.tracks[&s.to].channels as u32 / 2
                    && (!s.before_fx || s.source_pair == 0),
                id,
                "Send outside available channel pairs",
            )?;
            deps.get_mut(&s.from).unwrap().insert(s.to.clone());
        }
        while !deps.is_empty() {
            let Some(k) = deps
                .iter()
                .find(|(_, v)| v.iter().all(|x| !deps.contains_key(x)))
                .map(|(k, _)| k.clone())
            else {
                return Err(Error::new(
                    "E_CYCLE",
                    "routing",
                    format!("Cycle among {:?}", deps.keys()),
                ));
            };
            deps.remove(&k);
        }
        Ok(())
    }
}
