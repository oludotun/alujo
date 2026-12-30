//! A level of ready, independent tasks. Each task owns its state for all blocks.
//! Ordering is restored by node ID before a consumer can read the level.
use alujo_dsp::{environment::AudioFp, random::philox};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn schedule<T: Send>(
    count: usize,
    threads: usize,
    seed: u64,
    run: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    assert!((1..=24).contains(&threads));
    let mut ready: Vec<_> = (0..count).collect();
    for i in (1..count).rev() {
        let j = philox(31, 0, seed, i as u64)[0] as usize % (i + 1);
        ready.swap(i, j);
    }
    let next = AtomicUsize::new(0);
    let worker = || {
        let _state = AudioFp::enter();
        let mut done = Vec::new();
        while let Some(&id) = ready.get(next.fetch_add(1, Ordering::Relaxed)) {
            done.push((id, run(id)));
        }
        done
    };
    let mut result = std::thread::scope(|scope| {
        let handles: Vec<_> = (1..threads).map(|_| scope.spawn(worker)).collect();
        let mut result = worker();
        for h in handles {
            result.extend(h.join().unwrap());
        }
        result
    });
    result.sort_unstable_by_key(|x| x.0);
    result.into_iter().map(|(_, v)| v).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ten_thousand_schedules() {
        // Batch independent DAGs into a single parallel level. The reduction is
        // order sensitive; each graph has a different ready list.
        let hash = |seed| {
            let terms = schedule(30, 1, seed, |id| [1e20f64, 1., -1e20, 0.125, 2.][id % 5]);
            blake3::hash(&terms.iter().sum::<f64>().to_le_bytes())
        };
        let reference = hash(0);
        assert_eq!(reference, blake3::hash(&2.125f64.to_le_bytes()));
        let runs = schedule(10_000, 8, 123, |i| hash(i as u64));
        assert!(runs.into_iter().all(|h| h == reference));
    }
}
