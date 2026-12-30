use alujo_model::model::*;
use alujo_time::PPQ;
use serde_json::{Value, json};
use std::collections::BTreeSet;
pub fn notes(p: &Project, result: &mut Value) {
    let mut count = 0usize;
    let mut wrong = 0usize;
    let mut low = 128;
    let mut high = 0;
    let mut changes = vec![];
    let mut seen = BTreeSet::new();
    let mut grid = 0;
    let mut density = Map::<usize>::new();
    for (id, clip) in p.clips.iter().filter(|(_, c)| !c.mute) {
        let track = &p.tracks[&clip.track];
        if track.mute || track.chain.iter().any(|k| p.devices[k].kind == "drums") {
            continue;
        }
        for n in p.contents[&clip.content].notes.values().filter(|n| !n.mute) {
            let mut local = n.at - clip.offset;
            if let Some(period) = clip.loop_ticks {
                local = local.rem_euclid(period);
            }
            while local >= 0 && local < clip.length && count < 1_000_000 {
                let at = clip.at + local;
                let pitch = (i32::from(n.key) + clip.transpose).clamp(0, 127) as u8;
                low = low.min(pitch);
                high = high.max(pitch);
                let key = p.keys.iter().rev().find(|k| k.at <= at).unwrap();
                let scale = if key.scale.contains("minor") {
                    [0, 2, 3, 5, 7, 8, 10]
                } else {
                    [0, 2, 4, 5, 7, 9, 11]
                };
                if !scale.contains(&((pitch + 12 - key.tonic) % 12)) {
                    if wrong < 10 {
                        result["findings"].as_array_mut().unwrap().push(json!({"finding":"wrong_key","track":clip.track,"clip":id,"at":at,"key":pitch,"severity":0.5,"message":"Note outside the declared scale. Check whether this accidental is intentional."}));
                    }
                    wrong += 1;
                }
                let phase = at % (PPQ / 4);
                grid += phase.min(PPQ / 4 - phase);
                let mut bar_number = 1;
                let mut within_bar = 0;
                for (i, meter) in p.meter.iter().enumerate() {
                    let bar = p.bar_ticks(meter.at);
                    if let Some(next) = p.meter.get(i + 1).filter(|m| m.at <= at) {
                        bar_number += (next.at - meter.at + bar - 1) / bar;
                    } else {
                        bar_number += (at - meter.at) / bar;
                        within_bar = (at - meter.at) % bar;
                        break;
                    }
                }
                *density.entry(bar_number.to_string()).or_default() += 1;
                seen.insert((pitch, within_bar, n.length));
                count += 1;
                changes.push((at, 1));
                changes.push(((at + n.length).min(clip.at + clip.length), -1));
                if let Some(step) = clip.loop_ticks {
                    local += step;
                } else {
                    break;
                }
            }
        }
    }
    changes.sort_unstable();
    let (mut peak, mut active) = (0, 0);
    for (_, inc) in changes {
        active += inc;
        peak = peak.max(active);
    }
    let denom = count.max(1) as f64;
    result["notes"] = json!({"count":count,"key_fit":1.-wrong as f64/denom,"density_per_bar":density,
        "range":(count>0).then_some([low,high]),"peak_voices":peak,"repetition":(count-seen.len()) as f64/denom,
        "mean_sixteenth_error_ticks":grid as f64/denom});
}
