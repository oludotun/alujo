//! Offline analysis of the score. Pitch and harmony are evaluated in concert pitch.
use crate::theory;
use alujo_model::model::*;
use alujo_time::PPQ;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// As in the piano roll, the last overlapping chord in project order wins.
/// Sweep boundaries once so arbitrary clip iteration requires only a lookup.
fn timeline(p: &Project) -> BTreeMap<i64, Option<u16>> {
    let mut points = vec![];
    let mut masks = vec![];
    for (i, c) in p.chords.iter().enumerate() {
        points.push((c.at, true, i));
        points.push((c.at + c.length, false, i));
        masks.push(theory::chord_mask(c));
    }
    points.sort_unstable();
    let mut active = BTreeSet::new();
    let mut map = BTreeMap::new();
    for (tick, start, i) in points {
        if start {
            active.insert(i);
        } else {
            active.remove(&i);
        }
        map.insert(tick, active.last().and_then(|&n| masks[n]));
    }
    map
}
fn declared(p: &Project) -> Vec<Value> {
    p.chords
        .iter()
        .take(64)
        .map(|ch| {
            let key = &p.keys[p.keys.partition_point(|k| k.at <= ch.at) - 1];
            let scale = theory::scale(&key.scale);
            let degree = scale
                .and_then(|(_, s)| s.iter().position(|&v| (v + key.tonic) % 12 == ch.root))
                .map(|v| v + 1);
            let diatonic = theory::key_mask(key)
                .zip(theory::chord_mask(ch))
                .map(|(k, c)| k & c == c);
            json!({"at":ch.at,"root":ch.root,"quality":ch.quality,"bass":ch.bass,
               "scale_degree":degree,"diatonic":diatonic})
        })
        .collect()
}

#[derive(Default)]
struct Window {
    at: i64,
    end: i64,
    bar: i64,
    low: Option<u8>,
    classes: u16,
}
/// A bounded bar summary uses the longest sustained sonority with at least
/// two classes. Do not turn successive melody notes into a simultaneous chord.
fn sonorities(p: &Project, changes: &mut [(i64, i8, u8)]) -> (i32, Vec<Value>, bool) {
    changes.sort_unstable();
    let (mut peak, mut active) = (0, 0);
    let mut pitches = BTreeMap::<u8, i32>::new();
    let mut windows = Vec::<Window>::new();
    let mut limit = 0;
    let mut truncated = false;
    for (i, &(mut at, inc, pitch)) in changes.iter().enumerate() {
        active += i32::from(inc);
        peak = peak.max(active);
        if truncated {
            continue;
        }
        let count = pitches.entry(pitch).or_default();
        *count += i32::from(inc);
        if *count == 0 {
            pitches.remove(&pitch);
        }
        let Some(&(next, _, _)) = changes.get(i + 1) else {
            break;
        };
        if pitches.len() < 2 || at == next {
            continue;
        }
        let classes = pitches.keys().fold(0u16, |m, &k| m | 1 << (k % 12));
        if classes.count_ones() < 2 {
            continue;
        }
        while at < next {
            if at >= limit {
                if windows.len() == 64 {
                    truncated = true;
                    break;
                }
                let (bar, first, length) = p.bar_at(at);
                limit = first + length;
                windows.push(Window {
                    bar: bar + 1,
                    ..Default::default()
                });
            }
            let w = windows.last_mut().unwrap();
            let end = next.min(limit);
            if end - at > w.end - w.at {
                w.low = pitches.keys().next().copied();
                w.at = at;
                w.end = end;
                w.classes = classes;
            }
            at = end;
        }
    }
    let rows = windows
        .into_iter()
        .map(|w| {
            let low = w.low.unwrap();
            let bass = low % 12;
            let notes: Vec<_> = (bass..bass + 12)
                .filter(|&n| w.classes & (1 << (n % 12)) != 0)
                .collect();
            let names: Vec<_> = theory::identify(&notes)
                .iter()
                .map(|m| json!({"root":m.root,"quality":m.quality,"inversion":m.inversion}))
                .collect();
            json!({"bar":w.bar,"at":w.at,"length":w.end-w.at,"bass":low,"matches":names})
        })
        .collect();
    (peak, rows, truncated)
}
/// Analyze only the symbolic score, without opening audio files.
pub fn report(p: &Project) -> Value {
    let mut result = json!({"findings":[]});
    notes(p, &mut result);
    result
}
pub fn notes(p: &Project, result: &mut Value) {
    const LIMIT: usize = 1_000_000;
    let mut count = 0usize;
    let mut wrong = 0usize;
    let mut checked = 0usize;
    let (mut low, mut high) = (128, 0);
    let mut changes = vec![];
    let mut seen = BTreeSet::new();
    let mut grid = 0;
    let mut density = Map::<usize>::new();
    let keys: Vec<_> = p.keys.iter().map(theory::key_mask).collect();
    let harmony = timeline(p);
    let mut weights = [0u64; 12];
    let (mut covered, mut chord_tones, mut outside) = (0usize, 0usize, 0usize);
    let mut truncated = false;
    'clips: for (id, clip) in p.clips.iter().filter(|(_, c)| !c.mute) {
        let track = &p.tracks[&clip.track];
        if track.mute
            || track.role.eq_ignore_ascii_case("drums")
            || track.chain.iter().any(|k| p.devices[k].kind == "drums")
        {
            continue;
        }
        let range = theory::instrument(&track.role);
        let end = clip.at + clip.length;
        let shift = clip.loop_ticks.map_or(clip.offset, |t| clip.offset % t);
        for (note_id, n) in p.contents[&clip.content]
            .notes
            .iter()
            .filter(|(_, n)| !n.mute && n.chance > 0. && n.velocity > 0.)
        {
            if clip.loop_ticks.is_some_and(|step| n.at >= step) {
                continue;
            }
            let mut base = clip.at - shift;
            while base < end {
                let start = base + n.at;
                let at = start.max(clip.at);
                let stop = clip
                    .loop_ticks
                    .map_or(end, |step| end.min(base + step))
                    .min(start + n.length);
                base = clip.loop_ticks.map_or(end, |step| base + step);
                if at >= stop {
                    continue;
                }
                if count >= LIMIT {
                    truncated = true;
                    break 'clips;
                }
                let pitch = (i32::from(n.key) + clip.transpose).clamp(0, 127) as u8;
                low = low.min(pitch);
                high = high.max(pitch);
                let bit = 1 << (pitch % 12);
                weights[(pitch % 12) as usize] += (stop - at) as u64;
                if let Some(scale) = keys[p.keys.partition_point(|k| k.at <= at) - 1] {
                    checked += 1;
                    if scale & bit == 0 {
                        if wrong < 10 {
                            result["findings"].as_array_mut().unwrap().push(json!({"finding":"wrong_key","track":clip.track,"clip":id,"note":note_id,"at":at,"key":pitch,"severity":0.5,"message":"Note outside the declared scale. Check whether this accidental is intentional."}));
                        }
                        wrong += 1;
                    }
                }
                if let Some((_, Some(ch))) = harmony.range(..=at).next_back() {
                    covered += 1;
                    chord_tones += usize::from(ch & bit != 0);
                }
                if let Some(r) = range
                    && !r.contains(pitch)
                {
                    if outside < 10 {
                        result["findings"].as_array_mut().unwrap().push(json!({"finding":"instrument_range","track":clip.track,"clip":id,"note":note_id,"at":at,"key":pitch,"range":[r.low,r.high],"suggested_octave_pitch":r.fold(pitch),"severity":0.3,"message":"Outside the suggested sounding range for this role."}));
                    }
                    outside += 1;
                }
                let phase = at % (PPQ / 4);
                grid += phase.min(PPQ / 4 - phase);
                let (bar, first, _) = p.bar_at(at);
                *density.entry((bar + 1).to_string()).or_default() += 1;
                seen.insert((pitch, at - first, n.length));
                count += 1;
                changes.extend([(at, 1, pitch), (stop, -1, pitch)]);
            }
        }
    }
    let (peak, bars, more) = sonorities(p, &mut changes);
    let candidates: Vec<_> = theory::estimate_keys(&weights)
        .into_iter()
        .take(3)
        .map(|(tonic, scale, score)| json!({"tonic":tonic,"scale":scale,"score":score}))
        .collect();
    let denom = count.max(1) as f64;
    result["notes"] = json!({"count":count,"key_fit":(checked>0).then(||1.-wrong as f64/checked as f64),
        "key_checked":checked,"density_per_bar":density,"range":(count>0).then_some([low,high]),
        "peak_voices":peak,"repetition":(count-seen.len()) as f64/denom,
        "mean_sixteenth_error_ticks":grid as f64/denom,"truncated":truncated});
    result["harmony"] = json!({"pitch_class_ticks":weights,"key_candidates":candidates,
        "chord_fit":(covered>0).then(||chord_tones as f64/covered as f64),"chord_checked":covered,
        "out_of_range":outside,"declared":declared(p),"declared_truncated":p.chords.len()>64,
        "bars":bars,"bars_truncated":more});
}
