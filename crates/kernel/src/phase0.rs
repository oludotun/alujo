//! Offline reference graph. Each source owns its state. Two buses and one
//! return are evaluated in dependency order after the source level completes.
use crate::{
    BLOCK, Stereo,
    devices::{Reverb, Strip, sample, source},
    graph::schedule,
    score::{BASS, DRUMS, SOURCES, score},
    trace::Trace,
};
use alujo_dsp::{
    environment::AudioFp,
    simd::{Backend, F32x8},
};

pub const NODES: usize = SOURCES + 4;

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub rate: u32,
    pub workers: usize,
    pub simd: bool,
    pub device: usize,
}

fn check(samples: &mut [f32], node: usize) {
    for v in samples {
        if !v.is_finite() {
            *v = 0.;
            eprintln!("Non-finite output from node {node}");
        }
    }
}

pub fn render(settings: Settings, frames: usize, trace: &mut Trace) -> Vec<Stereo> {
    let Settings {
        rate,
        workers,
        simd,
        device,
    } = settings;
    assert!((8000..=192000).contains(&rate) && device > 0);
    let fp = AudioFp::enter();
    let backend = if simd {
        Backend::native()
    } else {
        Backend::SCALAR
    };
    let events = score(rate);
    let samples: [Vec<f32>; 6] = std::array::from_fn(sample);
    let n = frames.div_ceil(BLOCK) * BLOCK;
    let mut sources = schedule(SOURCES, workers, workers as u64 + device as u64, |id| {
        let mut local = Trace {
            enabled: trace.enabled,
            target: trace.target,
            ..Default::default()
        };
        let wave = if id < DRUMS {
            &[][..]
        } else {
            &samples[(id - DRUMS) / 3]
        };
        let mut data = source(id, rate, n, &events[id], wave, &mut local);
        check(&mut data, id);
        (data, local)
    });
    for (_, local) in &mut sources {
        if let Some(s) = local.dump.take() {
            trace.dump = Some(s);
        }
    }
    let mut strip = Strip::default();
    let mut reverb = Reverb::new(rate);
    let mut delay = [0.; 3];
    let mut output = Vec::with_capacity(n);
    for block in 0..n / BLOCK {
        fp.check();
        let start = block * BLOCK;
        let mut lead = [0.; BLOCK];
        let mut bass = [0.; BLOCK];
        let mut kick = [0.; BLOCK];
        let mut drums = [0.; BLOCK];
        let mut group = [0.; BLOCK];
        let mut send = [0.; BLOCK];
        let mut wet = [[0.; 2]; BLOCK];
        let mut master = [[0.; 2]; BLOCK];
        if trace.enabled {
            trace
                .hashes
                .extend(sources.iter().map(|s| s.1.hashes[block]));
        }
        for i in 0..BLOCK {
            let sum = |range: std::ops::Range<usize>| {
                range.map(|id| sources[id].0[start + i] as f64).sum::<f64>() as f32
            };
            // The detector delays its input by one frame. Delay the main paths equally.
            lead[i] = delay[0];
            bass[i] = delay[1];
            drums[i] = delay[2];
            kick[i] = sum(DRUMS..DRUMS + 3);
            delay = [
                sum(0..BASS),
                sources[BASS].0[start + i],
                sum(DRUMS..SOURCES),
            ];
        }
        trace.capture(block, SOURCES, || {
            format!("lead={lead:?}\nbass={bass:?}\nkick={kick:?}\nstrip={strip:?}")
        });
        trace.capture(block, SOURCES + 1, || {
            format!(
                "delayed drums={drums:?}\nnext delay={delay:?}\ninputs={:?}",
                sources[DRUMS..]
                    .iter()
                    .map(|s| &s.0[start..start + BLOCK])
                    .collect::<Vec<_>>()
            )
        });
        strip.process(rate as f64, start, &mut lead, &mut bass, &kick);
        for i in 0..BLOCK {
            group[i] = (lead[i] as f64 + bass[i] as f64) as f32;
        }
        check(&mut group, SOURCES);
        check(&mut drums, SOURCES + 1);
        trace.record(group.iter().copied());
        trace.record(drums.iter().copied());
        for i in (0..BLOCK).step_by(8) {
            let load = |s: &[f32]| F32x8(s[i..i + 8].try_into().unwrap());
            let tap = load(&drums).mul(F32x8([0.28; 8]), backend);
            send[i..i + 8].copy_from_slice(&load(&group).add(tap, backend).0);
        }
        trace.capture(block, SOURCES + 2, || {
            format!("send={send:?}\nreverb={reverb:?}")
        });
        reverb.process(start, &send, &mut wet, backend);
        check(wet.as_flattened_mut(), SOURCES + 2);
        trace.record(wet.iter().flatten().copied());
        trace.capture(block, SOURCES + 3, || {
            format!("group={group:?}\ndrums={drums:?}\nreturn={wet:?}")
        });
        for i in 0..BLOCK {
            let dry = group[i] as f64 + drums[i] as f64;
            master[i] = wet[i].map(|w| ((dry + w as f64) * 0.59) as f32);
        }
        check(master.as_flattened_mut(), SOURCES + 3);
        trace.record(master.iter().flatten().copied());
        output.extend(master);
    }
    // Simulate successive device pulls, including a partial final block.
    let mut callbacks = vec![[0.; 2]; frames];
    let mut cursor = 0;
    for dst in callbacks.chunks_mut(device) {
        let mut left = dst;
        while !left.is_empty() {
            let take = left.len().min(BLOCK - cursor % BLOCK);
            left[..take].copy_from_slice(&output[cursor..cursor + take]);
            cursor += take;
            left = &mut left[take..];
        }
    }
    callbacks
}
