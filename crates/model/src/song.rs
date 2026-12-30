//! Original, procedural test material with explicit ground truth.
use crate::{Error, Result, model::*};
use alujo_dsp::random::philox;
use alujo_time::PPQ;
use serde_json::{Value, json};
pub fn generate(seed: u64, level: u8, bars: usize, rate: u32) -> Result<Project> {
    if !(1..=5).contains(&level) || !(1..=512).contains(&bars) {
        return Err(Error::new(
            "E_RANGE",
            "testsong",
            "Choose difficulty 1–5 and 1–512 bars",
        ));
    }
    let bar = 4 * PPQ;
    let count = [3, 4, 6, 10, 16][level as usize - 1];
    let mut p = Project {
        id: format!("prj_s{seed:x}"),
        seed,
        sample_rate: rate,
        name: format!("Study {seed}"),
        length: bars as i64 * bar,
        ..Default::default()
    };
    let draw = |i, j| philox(seed as u32, (seed >> 32) as u32, i, j)[0];
    p.keys[0].tonic = (draw(0, 0) % 12) as u8;
    let tonic = p.keys[0].tonic;
    let degrees = [0u8, 2, 4, 5, 7, 9, 11];
    for (i, name) in ["Opening", "Flight", "Home"].into_iter().enumerate() {
        let start = bars * i / 3;
        let end = bars * (i + 1) / 3;
        if end > start {
            p.sections.insert(
                format!("sec_{i}"),
                Section {
                    name: name.into(),
                    at: start as i64 * bar,
                    length: (end - start) as i64 * bar,
                },
            );
        }
    }
    let mut roots = vec![];
    for i in 0..bars {
        let d = if i == 0 || i + 1 == bars {
            0
        } else {
            [1, 3, 4, 5][draw(i as u64, 1) as usize % 4]
        };
        roots.push(d);
        p.chords.push(Chord {
            at: i as i64 * bar,
            root: (tonic + degrees[d]) % 12,
            quality: if d == 1 || d == 5 { "minor" } else { "major" }.into(),
            ..Default::default()
        });
    }
    for i in 0..count {
        let id = format!("trk_{i:02}");
        let device = format!("dev_{i:02}");
        let content = format!("cnt_{i:02}");
        let role = [
            "drums",
            "bass",
            "keys",
            "lead",
            "pad",
            "pluck",
            "bell",
            "flute",
            "organ",
            "string",
            "brass",
            "soft keys",
            "dark pad",
            "soft pluck",
            "soft lead",
            "dark bass",
        ][i];
        let mut track = Track {
            name: role.into(),
            role: role.into(),
            order: format!("{i:02}"),
            chain: vec![device.clone()],
            gain_db: if i == 0 { -7. } else { -10. - i as f64 },
            pan: if i < 3 {
                0.
            } else {
                (draw(i as u64, 2) % 101) as f64 / 100. - 0.5
            },
            ..Default::default()
        };
        p.devices.insert(
            device,
            Device {
                kind: if i == 0 { "drums" } else { "synth" }.into(),
                preset: Some(if i == 0 { "studio" } else { role }.into()),
                ..Default::default()
            },
        );
        if level >= 3 && i == 3 {
            track.chain.push("dev_echo".into());
            p.devices.insert(
                "dev_echo".into(),
                Device {
                    kind: "delay".into(),
                    params: Map::from([("mix".into(), 0.14), ("feedback".into(), 0.22)]),
                    ..Default::default()
                },
            );
        }
        p.tracks.insert(id.clone(), track);
        let mut c = Content::default();
        for (b, &degree) in roots.iter().enumerate() {
            let pitch = |n: usize| tonic + degrees[n % 7] + 12 * (n / 7) as u8;
            let mut add = |key: u8, step: i64, len: i64, velocity: f64| {
                let note = Note {
                    key,
                    at: b as i64 * bar + step * PPQ / 4,
                    length: len * PPQ / 4,
                    velocity,
                    ..Default::default()
                };
                c.notes.insert(format!("not_{i}_{}", c.notes.len()), note);
            };
            match i {
                0 => {
                    for t in [0, 6, 8, 11] {
                        add(36, t, 1, 0.85);
                    }
                    for t in [4, 12] {
                        add(38, t, 1, 0.69);
                    }
                    for t in [2, 6, 10, 14] {
                        add(42, t, 1, 0.45);
                    }
                }
                1 => {
                    add(36 + pitch(degree), 0, 6, 0.78);
                    add(36 + pitch(degree + 4), 8, 4, 0.68);
                }
                2 | 4 => {
                    for interval in [0, 2, 4] {
                        add(
                            48 + pitch(degree + interval),
                            if i == 2 { 0 } else { 3 },
                            if i == 2 { 10 } else { 12 },
                            0.58,
                        );
                    }
                }
                _ => {
                    for t in 0..4 {
                        let r = draw((b * count + i) as u64, t + 7);
                        if t > 0 && r % 3 == 0 {
                            continue;
                        }
                        let step = (t * 4
                            + if b >= bars / 3 && b < 2 * bars / 3 {
                                2
                            } else {
                                0
                            }) as i64;
                        add(
                            60 + pitch(degree + (r % 5) as usize),
                            step,
                            2,
                            0.48 + f64::from(r % 23) / 100.,
                        );
                    }
                }
            }
        }
        p.contents.insert(content.clone(), c);
        p.clips.insert(
            format!("clp_{i}"),
            Clip {
                track: id,
                content,
                length: p.length,
                ..Default::default()
            },
        );
    }
    if level == 5 {
        p.master.push("dev_limit".into());
        p.devices.insert(
            "dev_limit".into(),
            Device {
                kind: "limiter".into(),
                ..Default::default()
            },
        );
    }
    p.validate()?;
    Ok(p)
}
pub fn answers(p: &Project) -> Value {
    json!({"project_hash":p.hash(),"seed":p.seed,"form":p.sections,"chords":p.chords,"key":p.keys,
        "tempo":p.tempo,"mix":p.tracks,"settings":p.devices,"master":p.master,"clips":p.clips,
        "notes":p.contents.iter().map(|(id,c)|(id,&c.notes)).collect::<std::collections::BTreeMap<_,_>>()})
}
