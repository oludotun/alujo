//! Offline only. A pool stays alive across all windows of a render.
//! No pool or synchronization primitive is used in the live engine.
use alujo_dsp::{environment::AudioFp, random::philox};
use rayon::prelude::*;

pub fn with_pool<T: Send>(workers: usize, f: impl FnOnce() -> T + Send) -> T {
    assert!((1..=24).contains(&workers));
    if workers == 1 {
        return f();
    }
    rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .spawn_handler(|thread| {
            std::thread::Builder::new().spawn(move || {
                let _fp = AudioFp::enter();
                thread.run();
            })?;
            Ok(())
        })
        .build()
        .expect("offline render pool")
        .install(f)
}

/// Shuffle only the references. Downstream sums always see the original slots.
pub fn sources<T: Send, const N: usize>(
    slots: &mut [T; N],
    seed: Option<u64>,
    run: impl Fn(usize, &mut T) + Send + Sync,
) {
    if let Some(seed) = seed {
        let mut iter = slots.iter_mut().enumerate();
        let mut ready: [_; N] = std::array::from_fn(|_| iter.next().unwrap());
        for i in (1..N).rev() {
            let j = philox(31, 0, seed, i as u64)[0] as usize % (i + 1);
            ready.swap(i, j);
        }
        ready.into_par_iter().for_each(|(i, slot)| run(i, slot));
    } else {
        for (i, slot) in slots.iter_mut().enumerate() {
            run(i, slot);
        }
    }
}

pub fn branches<A: Send, B: Send>(
    parallel: bool,
    left: impl FnOnce() -> A + Send,
    right: impl FnOnce() -> B + Send,
) -> (A, B) {
    if parallel {
        rayon::join(left, right)
    } else {
        (left(), right())
    }
}

#[test]
fn independent_branches_can_overlap() {
    use std::{sync::mpsc, time::Duration};
    with_pool(2, || {
        let (tx1, rx1) = mpsc::channel();
        let (tx2, rx2) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        branches(
            true,
            move || {
                tx1.send(()).unwrap();
                rx2.recv_timeout(timeout).unwrap();
            },
            move || {
                tx2.send(()).unwrap();
                rx1.recv_timeout(timeout).unwrap();
            },
        );
    });
}
