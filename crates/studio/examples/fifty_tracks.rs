//! Offline throughput benchmark. The clock is used only outside the audio path.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]
use alujo_studio::engine::Graph;
#[path = "support/fifty.rs"]
mod fifty;
use fifty::{RATE, SECONDS, fixture};
use std::{path::Path, time::Instant};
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
