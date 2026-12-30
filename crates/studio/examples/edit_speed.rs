//! Time durable edits in an already open project, including the journal flush.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)] // Benchmark clock only.
use alujo_studio::{model::*, store::Store};
use serde_json::json;
use std::{fs, time::Instant};

fn fixture(notes: usize) -> Project {
    let mut p = Project::default();
    for i in 0..100 {
        let track = format!("trk_{i}");
        let content = format!("cnt_{i}");
        let mut part = Content::default();
        for j in 0..notes / 100 {
            let at = j as i64 * 3840;
            part.notes.insert(
                format!("not_{i}_{j}"),
                Note {
                    at,
                    length: 3840,
                    ..Note::default()
                },
            );
        }
        p.tracks.insert(track.clone(), Track::default());
        p.contents.insert(content.clone(), part);
        p.clips.insert(
            format!("clp_{i}"),
            Clip {
                track,
                content,
                length: (notes / 100 * 3840) as i64,
                ..Clip::default()
            },
        );
    }
    p
}

fn main() {
    let n: usize = std::env::args().nth(1).map_or(100, |n| n.parse().unwrap());
    assert!(n > 0);
    for notes in [10_000, 80_000] {
        let root = std::env::temp_dir().join(format!("alujo-edit-{}-{notes}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut store = Store::create(&root, fixture(notes)).unwrap();
        for op in ["track.update", "clip.move"] {
            let mut times = vec![];
            for i in 0..n {
                let batch = if op == "track.update" {
                    json!([{"op":op,"id":"trk_0","value":{"gain_db":-((i%100) as f64+1.)/10.}}])
                } else {
                    json!([{"op":op,"id":"clp_0","value":{"at":(i+1)*3840}}])
                };
                let start = Instant::now();
                let reply = store.apply(batch, false).unwrap();
                times.push(start.elapsed().as_secs_f64() * 1000.);
                assert_eq!(reply["diff"].as_array().unwrap().len(), 1);
            }
            let first = times[0];
            let last = times[n - 1];
            times.sort_by(f64::total_cmp);
            let q = |percent: usize| times[(n * percent).div_ceil(100) - 1];
            println!(
                "{notes:>5} {op:<12} n={n} ms first={first:.3} p50={:.3} p95={:.3} p99={:.3} max={:.3} last={last:.3}",
                q(50),
                q(95),
                q(99),
                q(100)
            );
            assert_eq!(store.project.hash(), store.entries.last().unwrap().hash);
        }
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }
}
