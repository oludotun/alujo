//! Compare one complete send and stereo return, then the original per-tap loop.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)] // Benchmark clock only.
use alujo_dsp::{
    random::philox,
    simd::{Backend, F32x8},
};
use std::{hint::black_box, time::Instant};

fn median(mut run: impl FnMut()) -> f64 {
    const ITER: usize = 100_000;
    let mut times = [0.; 9];
    for i in 0..=times.len() {
        let t = Instant::now();
        for _ in 0..ITER {
            run();
        }
        let ns = t.elapsed().as_secs_f64() * 1e9 / ITER as f64;
        if i > 0 {
            times[i - 1] = ns;
        }
    }
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}
fn main() {
    if cfg!(debug_assertions) {
        panic!("use --release");
    }
    let taps = std::array::from_fn(|k| {
        std::array::from_fn(|i| philox(23, k as u32, 0, i as u64)[0] as i32 as f64 / 100_000.0)
    });
    let group = taps[0].map(|x| x as f32);
    let drums = taps[1].map(|x| x as f32);
    let mut wet = [[0.; 2]; 64];
    let mut send = [0.; 64];
    let mut expected = None;
    for backend in Backend::supported() {
        let send_ns = median(|| {
            backend.send(black_box(&group), black_box(&drums), black_box(&mut send));
        });
        let return_ns = median(|| {
            backend.stereo_return(black_box(&taps), black_box(&mut wet));
        });
        assert_eq!(*expected.get_or_insert((send, wet)), (send, wet));
        let original = median(|| {
            let input = black_box(&taps);
            let out = black_box(&mut wet);
            for (i, frame) in out.iter_mut().enumerate() {
                let x = F32x8(std::array::from_fn(|k| input[k][i] as f32));
                *frame = [0, 1].map(|side| {
                    let coeff = F32x8(std::array::from_fn(
                        |k| if k % 2 == side { 0.17 } else { 0.04 },
                    ));
                    x.mul(coeff, backend).sum()
                });
            }
        });
        assert_eq!(expected.unwrap().1, wet);
        println!(
            "{backend:?} send_ns={send_ns:.2} return_ns={return_ns:.2} per_tap_return_ns={original:.2}"
        );
    }
}
