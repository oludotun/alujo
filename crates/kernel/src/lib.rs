//! Shared live and offline project graph. The original probe remains
//! available for historical Phase 0 reproducibility checks.
#[cfg(feature = "project")]
pub mod engine;
#[cfg(feature = "project")]
use alujo_analysis::audio;
#[cfg(all(test, feature = "project"))]
use alujo_model::song;
#[cfg(feature = "project")]
use alujo_model::{Error, Result, model};
mod devices;
mod graph;
pub mod phase0;
#[path = "../../../tests/golden/phase0/score.rs"]
mod score;
pub mod trace;
use alujo_dsp::math::wide::{exp, sin, tanh};
use alujo_time::{Curve, MicroBpm, PPQ, TempoMap, TempoPoint, Tick};
use std::f64::consts::TAU;

pub const BLOCK: usize = 64;
pub use alujo_dsp::{Stereo, pcm_hash};
struct Tone {
    rate: u32,
    release: usize,
    frame: usize,
    state: f64,
}

impl Tone {
    fn next_block(&mut self) -> [Stereo; BLOCK] {
        let dt = 1.0 / self.rate as f64;
        let gain = 1.0 - exp(-TAU * 800.0 * dt);
        std::array::from_fn(|_| {
            let t = self.frame as f64 * dt;
            let envelope = (1.0 - exp(-200.0 * t))
                * exp(-20.0 * self.frame.saturating_sub(self.release) as f64 * dt);
            let dry = 0.25 * envelope * sin(TAU * 440.0 * t);
            self.state += gain * (dry - self.state);
            self.frame += 1;
            [dry as f32, tanh(self.state) as f32]
        })
    }
}

/// A one-second diagnostic tone. Consume full 64-frame blocks through a simulated
/// device callback, carrying the unused part of each block into the next call.
pub fn probe(rate: u32, device_frames: usize) -> Vec<Stereo> {
    assert!(rate > 0 && device_frames > 0);
    let point = |tick, bpm| TempoPoint {
        at: Tick(tick),
        bpm: MicroBpm(bpm),
        curve: Curve::Linear,
    };
    let map = TempoMap::new(rate, &[point(0, 96_000_000), point(PPQ, 140_000_000)]).unwrap();
    let mut tone = Tone {
        rate,
        release: map.frame_at(Tick(PPQ)).0 as usize,
        frame: 0,
        state: 0.0,
    };
    let mut output = vec![[0.0; 2]; rate as usize];
    let mut block = [[0.0; 2]; BLOCK];
    let mut cursor = BLOCK;
    for callback in output.chunks_mut(device_frames) {
        let mut remaining = callback;
        while !remaining.is_empty() {
            if cursor == BLOCK {
                block = tone.next_block();
                cursor = 0;
            }
            let take = remaining.len().min(BLOCK - cursor);
            remaining[..take].copy_from_slice(&block[cursor..cursor + take]);
            cursor += take;
            remaining = &mut remaining[take..];
        }
    }
    output
}
