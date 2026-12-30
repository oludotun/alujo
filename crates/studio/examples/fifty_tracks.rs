//! Offline throughput benchmark. The clock is used only outside the audio path.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]
use alujo_studio::{engine::Graph, model::*};
use alujo_time::PPQ;
use std::{path::Path, time::Instant};
const RATE: u32 = 48000;
const SECONDS: usize = 8;

fn fixture(auto: bool) -> Project {
    let length = 2 * PPQ * SECONDS as i64;
    let mut p = Project {
        sample_rate: RATE,
        length,
        ..Default::default()
    };
    for i in 0..50 {
        let tid = format!("trk_{i:02}");
        let content = format!("cnt_{i:02}");
        let voice = format!("dev_voice_{i:02}");
        let eq = format!("dev_eq_{i:02}");
        let compressor = format!("dev_comp_{i:02}");
        p.tracks.insert(
            tid.clone(),
            Track {
                chain: vec![voice.clone(), eq.clone(), compressor.clone()],
                gain_db: -24.,
                pan: f64::from(i) / 25. - 1.,
                ..Default::default()
            },
        );
        p.clips.insert(
            format!("clp_{i}"),
            Clip {
                track: tid,
                content: content.clone(),
                length,
                ..Default::default()
            },
        );
        p.contents.insert(
            content,
            Content {
                notes: Map::from([(
                    format!("not_{i}"),
                    Note {
                        key: 36 + i,
                        velocity: 0.8,
                        length,
                        ..Default::default()
                    },
                )]),
                ..Default::default()
            },
        );
        p.devices.insert(
            voice,
            Device {
                preset: Some("keys".into()),
                ..Default::default()
            },
        );
        p.devices.insert(
            eq.clone(),
            Device {
                kind: "eq".into(),
                params: Map::from([("band5_db".into(), 3.)]),
                ..Default::default()
            },
        );
        p.devices.insert(
            compressor,
            Device {
                kind: "compressor".into(),
                params: Map::from([("threshold_db".into(), -24.)]),
                ..Default::default()
            },
        );
        if auto {
            p.lanes.insert(
                format!("lan_{i}"),
                Lane {
                    target: eq,
                    param: "band5_db".into(),
                    points: vec![
                        Point { at: 0, value: 3. },
                        Point {
                            at: length / 2,
                            value: -3.,
                        },
                        Point {
                            at: length,
                            value: 3.,
                        },
                    ],
                },
            );
        }
    }
    p
}

fn main() {
    let workers: usize = std::env::args().nth(1).map_or(0, |s| s.parse().unwrap());
    let repetitions: usize = std::env::args().nth(2).map_or(5, |s| s.parse().unwrap());
    for auto in [false, true] {
        let p = fixture(auto);
        let mut reference = None;
        let mut times = Vec::new();
        for _ in 0..repetitions {
            let g = Graph::compile(&p, Path::new("."), false).unwrap();
            let time = Instant::now();
            let y = if workers == 0 {
                g.finish()
            } else {
                g.finish_with_workers(workers)
            }
            .unwrap();
            let elapsed = time.elapsed().as_secs_f64();
            times.push(elapsed);
            assert_eq!(y.master.len(), RATE as usize * SECONDS);
            assert!(y.master.iter().any(|x| x[0] > 0.01));
            let hash = alujo_kernel::pcm_hash(RATE, &y.master);
            assert_eq!(*reference.get_or_insert(hash), hash);
            // Pinned before optimizing either workload.
            let expected = if auto {
                "bfcb0632b2be9ded1db8d7086c08d4adeeae08c27788050157a1e61846ca9068"
            } else {
                "2412e392acf7c2d8707cd39a4c492e42d0ee220757bbc95033d32784559b0be5"
            };
            assert_eq!(hash.to_string(), expected);
        }
        times.sort_by(f64::total_cmp);
        let t = times[times.len() / 2];
        println!(
            "workers {workers} automation {auto}: {times:.4?} s; median {:.2}x; {}",
            SECONDS as f64 / t,
            reference.unwrap()
        );
    }
}
