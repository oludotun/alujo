//! End-to-end offline render timing, including setup, excluding PCM hashing.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)] // Benchmark clock only.
use alujo_kernel::{
    pcm_hash,
    phase0::{Settings, render},
};
use std::time::Instant;

fn main() {
    if cfg!(debug_assertions) {
        panic!("use --release");
    }
    let mut reference = None;
    let mut times = [[0.; 5]; 8];
    for pass in 0..6 {
        for i in 0..8 {
            let job = (i + pass * 3) % 8;
            let workers = [1, 2, 8, 24][job / 2];
            let simd = job % 2 == 1;
            let settings = Settings {
                rate: 48000,
                workers,
                simd,
                device: 441,
            };
            let start = Instant::now();
            let pcm = render(settings, 48000 * 60, &mut Default::default());
            let ms = start.elapsed().as_secs_f64() * 1000.;
            let hash = pcm_hash(48000, &pcm);
            assert_eq!(*reference.get_or_insert(hash), hash);
            if pass > 0 {
                times[job][pass - 1] = ms;
            }
        }
    }
    println!(
        "48 kHz, 60 seconds, 441-frame pulls, {}",
        reference.unwrap()
    );
    println!("workers simd median_ms realtime_x min_ms max_ms");
    for (job, row) in times.iter_mut().enumerate() {
        row.sort_by(f64::total_cmp);
        println!(
            "{} {} {:.3} {:.1} {:.3} {:.3}",
            [1, 2, 8, 24][job / 2],
            job % 2 == 1,
            row[2],
            60000. / row[2],
            row[0],
            row[4]
        );
    }
}
