//! Inspect the effect of production decisions on a fresh, unnormalized mix.
//! Counterfactual renders are opt-in. No files, project state or receipts change.
use crate::{Result, engine, model::*};
use alujo_dsp::math::wide::ln;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

pub fn audit(p: &Project, root: &Path) -> Result<Value> {
    let full = engine::render(p, root, false)?.master;
    let mut passes = true;
    let mut impacts = json!({});
    let mut check = |category: &str, changed: Project| -> Result<()> {
        let alternate = engine::render(&changed, root, false)?.master;
        let power = full
            .iter()
            .flatten()
            .zip(alternate.iter().flatten())
            .map(|(&x, &y)| {
                let d = x as f64 - y as f64;
                d * d
            })
            .sum::<f64>()
            / (2 * full.len()) as f64;
        impacts[category] = if power > 0. {
            json!(10. * ln(power) / ln(10.))
        } else {
            Value::Null
        };
        passes &= power > 1e-7;
        Ok(())
    };
    let mut inserts = p.clone();
    for track in p
        .tracks
        .values()
        .filter(|t| matches!(t.kind.as_str(), "instrument" | "audio"))
    {
        for id in &track.chain {
            let d = inserts.devices.get_mut(id).unwrap();
            if !matches!(d.kind.as_str(), "drums" | "sampler" | "synth") {
                d.bypass = true;
            }
        }
    }
    check("inserts", inserts)?;
    let mut returns = p.clone();
    returns
        .sends
        .retain(|_, s| p.tracks[&s.to].kind != "return");
    check("sends", returns)?;
    let mut static_mix = p.clone();
    // Keep the initial setting. A constant offset alone cannot pass as motion.
    for lane in static_mix.lanes.values_mut() {
        lane.points.truncate(1);
    }
    check("automation", static_mix)?;
    let mut master = p.clone();
    for id in &p.master {
        master.devices.get_mut(id).unwrap().bypass = true;
    }
    check("master", master)?;
    let mut forms = BTreeSet::new();
    for section in p.sections.values() {
        let start = section.at;
        let end = start + section.length;
        let signature = p
            .clips
            .values()
            .filter(|c| {
                !c.mute && !p.tracks[&c.track].mute && c.at < end && c.at + c.length > start
            })
            .map(|c| (&c.track, &c.content, c.transpose, c.gain_db.to_bits()))
            .collect::<BTreeSet<_>>();
        if !signature.is_empty() {
            forms.insert(signature);
        }
    }
    let loops = p
        .clips
        .values()
        .filter(|c| {
            !c.mute && !p.tracks[&c.track].mute && c.loop_ticks.is_some_and(|n| c.length >= 2 * n)
        })
        .count();
    let voices = p
        .tracks
        .iter()
        .filter(|(id, track)| !track.mute && p.clips.values().any(|c| !c.mute && &c.track == *id))
        .flat_map(|(_, track)| track.chain.iter().map(|id| &p.devices[id]))
        .filter(|d| !d.bypass && d.kind == "synth")
        .filter_map(|d| d.preset.as_deref())
        .filter(|v| engine::has_preset(v))
        .collect::<BTreeSet<_>>();
    let passed = passes && forms.len() >= 3 && loops > 0 && voices.len() >= 2;
    Ok(
        json!({"mix_delta_dbfs":impacts,"distinct_sections":forms.len(),"looping_clips":loops,
        "synth_presets":voices,"passed":passed}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arrangement_example_passes_the_mix_checks() {
        let mut batch: Value =
            serde_json::from_str(include_str!("../../../examples/arrangement.json")).unwrap();
        let project = Project {
            sample_rate: 24000,
            ..Default::default()
        };
        let p = crate::ops::edit(&project, batch["ops"].as_array_mut().unwrap(), 1).unwrap();
        let report = audit(&p, Path::new(".")).unwrap();
        assert_eq!(report["passed"], true, "{report}");
    }

    #[test]
    fn a_dry_song_cannot_pass_by_adding_inert_controls() {
        let mut p = crate::song::generate(35, 1, 3, 8000).unwrap();
        p.lanes.insert(
            "lan_gain".into(),
            Lane {
                target: "trk_00".into(),
                param: "gain_db".into(),
                points: vec![Point { at: 0, value: 1. }, Point { at: 100, value: 1. }],
            },
        );
        p.master.push("dev_master".into());
        p.devices.insert(
            "dev_master".into(),
            Device {
                kind: "utility".into(),
                ..Default::default()
            },
        );
        let report = audit(&p, Path::new(".")).unwrap();
        assert_eq!(report["passed"], false);
        for field in ["master", "inserts", "sends", "automation"] {
            assert!(report["mix_delta_dbfs"][field].is_null());
        }
    }
}
