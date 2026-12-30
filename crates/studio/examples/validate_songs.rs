//! Acceptance fixtures for P1-16, P1-17, P1-18. Run with --release.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)] // Benchmark clock only.

use alujo_dsp::math::wide::{cos, exp};
use alujo_kernel::Stereo;
use alujo_studio::{
    engine::{self, Graph},
    inspect,
    model::*,
    song,
    store::Store,
};
use alujo_time::PPQ;
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{
    f64::consts::{FRAC_PI_2, LN_10},
    fs,
    path::Path,
    time::Instant,
};

const BAR: i64 = PPQ * 4;
const BARS: usize = 3;

const SONGS: u64 = 1000;

fn overview() {
    let mut p = song::generate(950, 5, 12, 48000).unwrap();
    // Add a second part for each of fourteen roles, with its own voice.
    for i in 16..30 {
        let from = i - 14;
        let mut part = p.tracks[&format!("trk_{from:02}")].clone();
        let id = format!("trk_{i:02}");
        let device = format!("dev_{i:02}");
        let mut clip = p.clips[&format!("clp_{from}")].clone();
        clip.track = id.clone();
        p.clips.insert(format!("clp_{i}"), clip);
        p.devices
            .insert(device.clone(), p.devices[&part.chain[0]].clone());
        part.chain = vec![device];
        part.order = format!("{i:02}");
        p.tracks.insert(id, part);
    }
    let path = std::env::temp_dir().join(format!("alujo-overview-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let store = Store::create(&path, p).unwrap();
    let v = inspect::overview(&store);
    drop(store);
    fs::remove_dir_all(path).unwrap();
    let rows = v["tracks"].as_array().unwrap();
    assert_eq!(rows.len(), 30);
    for (i, row) in rows.iter().enumerate() {
        let line = row.as_str().unwrap();
        assert!(
            line.contains(&format!("trk_{i:02}")) && line.contains("+++") && line.contains("dB")
        );
    }
    for field in ["key", "form", "tempo", "revision", "warnings"] {
        assert!(!v[field].is_null());
    }
    // Each ordinary byte-BPE token consumes at least one UTF-8 byte.
    let bytes = v.to_string().len();
    println!("30-track overview {bytes} UTF-8 bytes");
    assert!(bytes <= 1500, "{v}");
}

fn library() {
    let mut p = Project::default();
    let supplied = 10_000 - engine::kits().len() - engine::presets().len();
    for i in 0..supplied {
        let role = if i + 1 == supplied {
            "contrabass"
        } else {
            "percussion"
        };
        let tag = if i + 2 == supplied {
            "sul ponticello"
        } else {
            "bright"
        };
        p.assets.insert(
            format!("{i:064x}"),
            Asset {
                name: format!("{role} {i}"),
                tags: vec![role.into(), tag.into()],
                frames: 1024,
                ..Default::default()
            },
        );
    }
    p.validate().unwrap();
    for (search, n) in [
        ("CONTRABASS", 1),
        ("sul ponticello", 1),
        ("synth bass", 1),
        ("absent", 0),
    ] {
        let mut times = Vec::new();
        for _ in 0..100 {
            let start = Instant::now();
            let v = inspect::library(&p, search);
            times.push(start.elapsed().as_secs_f64() * 1000.);
            let hits = v.as_array().unwrap();
            assert_eq!(hits.len(), n);
            if search == "synth bass" {
                assert_eq!(hits[0]["kind"], "synth");
                assert_eq!(hits[0]["name"], "bass");
            } else if n > 0 {
                assert!(
                    hits[0]
                        .to_string()
                        .to_lowercase()
                        .contains(&search.to_lowercase())
                );
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{search}: p50 {:.3} ms, p95 {:.3} ms, max {:.3} ms",
            times[49], times[94], times[99]
        );
        assert!(times[99] < 50.);
    }
}

// Decode the answer sheet as a consumer would. Check harmony against
// simultaneous keyboard notes and independent bass events. Do not draw from
// the generator RNG, use its degree table or call it a second time.
fn check_answers(p: &Project, a: &Value, level: u8) -> usize {
    let expected = [3, 4, 6, 10, 16][usize::from(level - 1)];
    assert_eq!(a["project_hash"], p.hash());
    assert_eq!(a["seed"], p.seed);
    assert_eq!(a["tempo"][0]["bpm"], 120.);
    assert_eq!(a["mix"], json!(p.tracks));
    assert_eq!(a["clips"], json!(p.clips));
    assert_eq!(a["settings"], json!(p.devices));
    assert_eq!(a["master"], json!(p.master));
    assert_eq!(p.tracks.len(), expected);
    assert_eq!(p.master.len(), usize::from(level == 5));
    if level == 5 {
        assert_eq!(p.devices[&p.master[0]].kind, "limiter");
    }
    let mut sections: Vec<Section> = serde_json::from_value::<Map<Section>>(a["form"].clone())
        .unwrap()
        .into_values()
        .collect();
    sections.sort_by_key(|s| s.at);
    assert_eq!(sections.len(), BARS);
    for (i, section) in sections.iter().enumerate() {
        assert_eq!((section.at, section.length), (BAR * i as i64, BAR));
        assert_eq!(section.name, ["Opening", "Flight", "Home"][i]);
    }
    let notes: Map<Map<Note>> = serde_json::from_value(a["notes"].clone()).unwrap();
    let chords: Vec<Chord> = serde_json::from_value(a["chords"].clone()).unwrap();
    let part = |role: &str| {
        let clip = p
            .clips
            .values()
            .find(|clip| p.tracks[&clip.track].role == role)
            .unwrap();
        &notes[&clip.content]
    };
    assert_eq!(chords.len(), BARS);
    let mut tonic = 0;
    for (bar, chord) in chords.iter().enumerate() {
        let t = bar as i64 * BAR;
        let mut triad = part("keys")
            .values()
            .filter(|n| n.at == t)
            .map(|n| n.key)
            .collect::<Vec<_>>();
        triad.sort_unstable();
        assert_eq!(triad.len(), 3);
        let root = triad[0] % 12;
        if bar == 0 {
            tonic = root;
        }
        let quality = match (triad[1] - triad[0], triad[2] - triad[0]) {
            (4, 7) => "major",
            (3, 7) => "minor",
            _ => panic!("non-triad {triad:?}"),
        };
        assert_eq!(
            (chord.at, chord.length, chord.root, chord.quality.as_str()),
            (t, BAR, root, quality)
        );
        let bass = |at| part("bass").values().find(|n| n.at == at).unwrap().key % 12;
        assert_eq!(bass(t), root);
        assert_eq!(bass(t + BAR / 2), triad[2] % 12);
        let mut drums = [0; 3];
        for n in part("drums")
            .values()
            .filter(|n| (t..t + BAR).contains(&n.at))
        {
            drums[match n.key {
                36 => 0,
                38 => 1,
                42 => 2,
                _ => panic!("unexpected drum"),
            }] += 1;
        }
        assert_eq!(drums, [4, 2, 4]);
    }
    assert_eq!(chords.last().unwrap().root, tonic);
    assert_eq!(a["key"][0]["tonic"], tonic);
    assert_eq!(a["key"][0]["scale"], "major");
    assert_eq!(notes.len(), expected);
    let mut count = 0;
    for c in p.clips.values() {
        let t = &p.tracks[&c.track];
        let instrument = &p.devices[&t.chain[0]];
        let drums = t.role == "drums";
        assert_eq!(instrument.kind, if drums { "drums" } else { "synth" });
        assert_eq!(
            instrument.preset.as_deref(),
            Some(if drums { "studio" } else { &t.role })
        );
        assert_eq!(notes[&c.content], p.contents[&c.content].notes);
        for n in notes[&c.content].values() {
            assert!(n.at >= 0 && n.at + n.length <= p.length && n.at % (PPQ / 4) == 0);
            if !drums {
                assert!(matches!(
                    (n.key + 12 - tonic) % 12,
                    0 | 2 | 4 | 5 | 7 | 9 | 11
                ));
                count += 1;
            }
        }
    }
    let mut analysis = json!({"findings":[]});
    inspect::notes(p, &mut analysis);
    assert_eq!(analysis["notes"]["count"], count);
    assert_eq!(analysis["findings"], json!([]));
    count
}

fn check_signal(s: &[Stereo], frames: usize) -> f32 {
    assert_eq!(s.len(), frames);
    let mut peak = 0.0_f32;
    for &x in s.iter().flatten() {
        assert!(x.is_finite());
        peak = peak.max(x).max(-x);
    }
    assert!(peak > 0.0001);
    peak
}

fn one(seed: u64, rate: u32) -> (usize, f32, blake3::Hash) {
    let level = (seed % 5 + 1) as u8;
    let frames = rate as usize * 2 * BARS;
    let p = song::generate(seed, level, BARS, rate).unwrap();
    let a = song::answers(&p);
    let count = check_answers(&p, &a, level);
    let output = Graph::compile(&p, Path::new("."), true)
        .unwrap()
        .finish_with_workers(1)
        .unwrap();
    let peak = check_signal(&output.master, frames);
    assert!(peak < 1., "seed {seed} peak {peak}");
    let mut mix = vec![[0.0_f64; 2]; frames];
    for (id, t) in &p.tracks {
        let dry = &output.dry[id];
        let wet = &output.stems[id];
        check_signal(dry, frames);
        check_signal(wet, frames);
        let clip = p.clips.values().find(|c| &c.track == id).unwrap();
        let onset = p.contents[&clip.content]
            .notes
            .values()
            .map(|n| n.at)
            .min()
            .unwrap();
        let expected = (onset * i64::from(rate) / (2 * PPQ)) as usize;
        let first = dry.iter().position(|x| *x != [0.; 2]).unwrap();
        assert!(
            (expected..expected + rate as usize / 100).contains(&first),
            "seed {seed}, track {id} starts at {first}, expected {expected}"
        );
        let gain = exp(t.gain_db * LN_10 / 20.);
        let gains = [
            gain * cos(t.pan.max(0.) * FRAC_PI_2),
            gain * cos(t.pan.min(0.) * FRAC_PI_2),
        ];
        for ((x, y), sum) in dry.iter().zip(wet).zip(&mut mix) {
            for k in 0..2 {
                if t.chain.len() == 1 {
                    let err = f64::from(y[k]) - f64::from(x[k]) * gains[k];
                    assert!((-1e-6..=1e-6).contains(&err));
                }
                sum[k] += f64::from(y[k]);
            }
        }
    }
    if level < 5 {
        for (sum, m) in mix.iter().zip(&output.master) {
            assert_eq!(sum.map(|x| x as f32), *m);
        }
    }
    (count, peak, alujo_kernel::pcm_hash(rate, &output.master))
}

fn main() {
    overview();
    library();
    let start = Instant::now();
    let rate = if std::env::args().any(|arg| arg == "--quick") {
        8000
    } else {
        48000
    };
    let results = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap()
        .install(|| {
            (0..SONGS)
                .into_par_iter()
                .map(|seed| one(seed, rate))
                .collect::<Vec<_>>()
        });
    assert_eq!(results.len(), SONGS as usize);
    let mut hash = blake3::Hasher::new();
    for (_, _, h) in &results {
        hash.update(h.as_bytes());
    }
    println!(
        "{} songs at {rate} Hz, {} pitched notes, peak {:.6}, digest {}, {:.2} s",
        results.len(),
        results.iter().map(|v| v.0).sum::<usize>(),
        results.iter().map(|v| v.1).fold(0., f32::max),
        hash.finalize(),
        start.elapsed().as_secs_f64()
    );
}
