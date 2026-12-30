//! One stateful 64-frame graph for offline renders and live device pulls.
use crate::{
    BLOCK, Stereo,
    devices::{Rates, Reverb, Strip, Voice, sample},
    graph,
    score::{BASS, DRUMS, Event, SOURCES, score},
    trace::Trace,
};
use alujo_dsp::{environment::AudioFp, simd::Backend};

pub const NODES: usize = SOURCES + 4;
// Amortize worker handoffs offline. The device path always uses one block.
const WINDOW: usize = 64;
type Mono = [f32; BLOCK];
type Output = [Stereo; BLOCK];

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub rate: u32,
    pub workers: usize,
    pub simd: bool,
    pub device: usize,
}

// Keep I/O out of the callback. Report the offending nodes after playback.
fn check(samples: &mut [f32], node: usize) -> u32 {
    let mut flags = 0;
    for v in samples {
        if !v.is_finite() {
            *v = 0.;
            flags |= 1 << node;
        }
    }
    flags
}

struct Source {
    voice: Voice,
    events: Vec<Event>,
    audio: Vec<Mono>,
    trace: Trace,
    faults: u32,
}

struct Front {
    rate: u32,
    rates: Rates,
    sources: [Source; SOURCES],
    samples: [Vec<f32>; 6],
    strip: Strip,
    delay: [f32; 3],
}

struct Window {
    first: usize,
    count: usize,
    group: Vec<Mono>,
    drums: Vec<Mono>,
    trace: Trace,
    faults: u32,
}

impl Window {
    fn new(size: usize, trace: &Trace) -> Self {
        Self {
            first: 0,
            count: 0,
            group: vec![[0.; BLOCK]; size],
            drums: vec![[0.; BLOCK]; size],
            trace: Trace {
                enabled: trace.enabled,
                target: trace.target,
                ..Default::default()
            },
            faults: 0,
        }
    }
}

impl Front {
    fn new(rate: u32, size: usize) -> Self {
        assert!((8000..=192000).contains(&rate));
        Self {
            rate,
            rates: Rates::new(rate),
            sources: score(rate).map(|events| Source {
                voice: Voice::default(),
                events,
                audio: vec![[0.; BLOCK]; size],
                trace: Trace::default(),
                faults: 0,
            }),
            samples: std::array::from_fn(sample),
            strip: Strip::default(),
            delay: [0.; 3],
        }
    }

    fn process(&mut self, first: usize, count: usize, seed: Option<u64>, dst: &mut Window) {
        dst.first = first;
        dst.count = count;
        let trace = &mut dst.trace;
        trace.hashes.clear();
        graph::sources(&mut self.sources, seed, |id, src| {
            src.trace.enabled = trace.enabled;
            src.trace.target = trace.target;
            src.trace.hashes.clear();
            let wave = if id < DRUMS {
                &[][..]
            } else {
                &self.samples[(id - DRUMS) / 3]
            };
            for (b, chunk) in src.audio[..count].iter_mut().enumerate() {
                AudioFp::check_current();
                let block = first + b;
                src.trace.capture(block, id, || {
                    format!(
                        "voice={:?}\nevents={:?}\nsamples={wave:?}",
                        src.voice, src.events
                    )
                });
                src.voice
                    .process(id, &self.rates, block * BLOCK, &src.events, wave, chunk);
                src.faults |= check(chunk, id);
                src.trace.record(chunk.iter().copied());
            }
        });
        for src in &mut self.sources {
            dst.faults |= src.faults;
            if let Some(s) = src.trace.dump.take() {
                trace.dump = Some(s);
            }
        }

        let sources = &self.sources;
        let [lead_delay, bass_delay, drum_delay] = &mut self.delay;
        let target = trace.target;
        let sum = |b: usize, i: usize, range: std::ops::Range<usize>| {
            range.map(|id| sources[id].audio[b][i] as f64).sum::<f64>() as f32
        };
        // Both branches read immutable source blocks. The kick sidechain
        // needs the undelayed kick, independent of the drums bus result.
        let (strip_faults, (drum_faults, drum_dump)) = graph::branches(
            seed.is_some(),
            || {
                let mut faults = 0;
                for (b, group) in dst.group[..count].iter_mut().enumerate() {
                    let mut lead = [0.; BLOCK];
                    let mut bass = [0.; BLOCK];
                    let mut kick = [0.; BLOCK];
                    for i in 0..BLOCK {
                        lead[i] = *lead_delay;
                        bass[i] = *bass_delay;
                        *lead_delay = sum(b, i, 0..BASS);
                        *bass_delay = sources[BASS].audio[b][i];
                        kick[i] = sum(b, i, DRUMS..DRUMS + 3);
                    }
                    trace.capture(first + b, SOURCES, || {
                        format!(
                            "lead={lead:?}\nbass={bass:?}\nkick={kick:?}\nstrip={:?}",
                            self.strip
                        )
                    });
                    self.strip.process(
                        self.rate as f64,
                        (first + b) * BLOCK,
                        &mut lead,
                        &mut bass,
                        &kick,
                    );
                    for i in 0..BLOCK {
                        group[i] = (lead[i] as f64 + bass[i] as f64) as f32;
                    }
                    faults |= check(group, SOURCES);
                }
                faults
            },
            || {
                let mut local = Trace {
                    target,
                    ..Default::default()
                };
                let mut faults = 0;
                for (b, drums) in dst.drums[..count].iter_mut().enumerate() {
                    for (i, d) in drums.iter_mut().enumerate() {
                        *d = *drum_delay;
                        *drum_delay = sum(b, i, DRUMS..SOURCES);
                    }
                    local.capture(first + b, SOURCES + 1, || {
                        format!(
                            "delayed drums={drums:?}\nnext delay={drum_delay:?}\ninputs={:?}",
                            sources[DRUMS..]
                                .iter()
                                .map(|s| &s.audio[b])
                                .collect::<Vec<_>>()
                        )
                    });
                    faults |= check(drums, SOURCES + 1);
                }
                (faults, local.dump)
            },
        );
        dst.faults |= strip_faults | drum_faults;
        if let Some(s) = drum_dump {
            trace.dump = Some(s);
        }
        if trace.enabled {
            for b in 0..count {
                trace
                    .hashes
                    .extend(sources.iter().map(|s| s.trace.hashes[b]));
                trace.record(dst.group[b].iter().copied());
                trace.record(dst.drums[b].iter().copied());
            }
        }
    }
}

struct Return {
    reverb: Reverb,
    backend: Backend,
    faults: u32,
}
impl Return {
    fn new(rate: u32, simd: bool) -> Self {
        Self {
            reverb: Reverb::new(rate),
            backend: if simd {
                Backend::native()
            } else {
                Backend::SCALAR
            },
            faults: 0,
        }
    }

    fn process(&mut self, src: &mut Window, trace: &mut Trace, mut write: impl FnMut(&Output)) {
        self.faults |= src.faults;
        if let Some(s) = src.trace.dump.take() {
            trace.dump = Some(s);
        }
        for b in 0..src.count {
            AudioFp::check_current();
            let block = src.first + b;
            let group = &src.group[b];
            let drums = &src.drums[b];
            if trace.enabled {
                let width = SOURCES + 2;
                trace
                    .hashes
                    .extend_from_slice(&src.trace.hashes[b * width..(b + 1) * width]);
            }
            let mut send = [0.; BLOCK];
            let mut wet = [[0.; 2]; BLOCK];
            let mut master = [[0.; 2]; BLOCK];
            self.backend.send(group, drums, &mut send);
            trace.capture(block, SOURCES + 2, || {
                format!("send={send:?}\nreverb={:?}", self.reverb)
            });
            self.reverb
                .process(block * BLOCK, &send, &mut wet, self.backend);
            self.faults |= check(wet.as_flattened_mut(), SOURCES + 2);
            trace.record(wet.iter().flatten().copied());
            trace.capture(block, SOURCES + 3, || {
                format!("group={group:?}\ndrums={drums:?}\nreturn={wet:?}")
            });
            for i in 0..BLOCK {
                let dry = group[i] as f64 + drums[i] as f64;
                master[i] = wet[i].map(|w| ((dry + w as f64) * 0.59) as f32);
            }
            self.faults |= check(master.as_flattened_mut(), SOURCES + 3);
            trace.record(master.iter().flatten().copied());
            write(&master);
        }
    }
}

/// Construct off the device thread. No history of rendered output is retained.
/// A partial pull carries at most 63 unused frames into the next callback.
pub struct Live {
    front: Front,
    bus: Window,
    tail: Return,
    block: usize,
    output: Output,
    cursor: usize,
}

impl Live {
    pub fn new(rate: u32, simd: bool) -> Self {
        let _fp = AudioFp::enter();
        Self {
            front: Front::new(rate, 1),
            bus: Window::new(1, &Trace::default()),
            tail: Return::new(rate, simd),
            block: 0,
            output: [[0.; 2]; BLOCK],
            cursor: BLOCK,
        }
    }

    pub fn pull(&mut self, mut dst: &mut [Stereo]) {
        let fp = AudioFp::enter();
        while !dst.is_empty() {
            if self.cursor == BLOCK {
                fp.check();
                self.front.process(self.block, 1, None, &mut self.bus);
                self.tail
                    .process(&mut self.bus, &mut Trace::default(), |out| {
                        self.output = *out
                    });
                self.block += 1;
                self.cursor = 0;
            }
            let n = dst.len().min(BLOCK - self.cursor);
            dst[..n].copy_from_slice(&self.output[self.cursor..self.cursor + n]);
            self.cursor += n;
            dst = &mut dst[n..];
        }
    }

    pub fn blocks_rendered(&self) -> usize {
        self.block
    }
    pub fn fault_mask(&self) -> u32 {
        self.tail.faults
    }
}

pub fn render(settings: Settings, frames: usize, trace: &mut Trace) -> Vec<Stereo> {
    let Settings {
        rate,
        workers,
        simd,
        device,
    } = settings;
    assert!(device > 0);
    let _fp = AudioFp::enter();
    let mut front = Front::new(rate, WINDOW);
    let mut tail = Return::new(rate, simd);
    let mut current = Window::new(WINDOW, trace);
    let mut next = Window::new(WINDOW, trace);
    let mut output = vec![[0.; 2]; frames];
    let blocks = frames.div_ceil(BLOCK);
    let mut cursor = 0;
    let mut write = |block: &[Stereo; BLOCK]| {
        let mut offset = 0;
        while offset < BLOCK && cursor < frames {
            let n = (device - cursor % device)
                .min(BLOCK - offset)
                .min(frames - cursor);
            output[cursor..cursor + n].copy_from_slice(&block[offset..offset + n]);
            offset += n;
            cursor += n;
        }
    };
    graph::with_pool(workers, || {
        // Double buffering lets the previous window's reverb and master
        // overlap the next window's instruments, sidechain and bus mix.
        for first in (0..blocks).step_by(WINDOW) {
            let count = WINDOW.min(blocks - first);
            let seed = (workers > 1).then_some((first ^ device ^ workers) as u64);
            graph::branches(
                workers > 1,
                || front.process(first, count, seed, &mut next),
                || tail.process(&mut current, trace, &mut write),
            );
            std::mem::swap(&mut current, &mut next);
        }
        tail.process(&mut current, trace, &mut write);
    });
    assert_eq!(
        tail.faults, 0,
        "non-finite audio node mask {:#x}",
        tail.faults
    );
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_thousand_schedules_match_live_graph() {
        let mut live = Live::new(48000, false);
        let mut front = Front::new(48000, 1);
        let mut tail = Return::new(48000, true);
        let mut trace = Trace::default();
        let mut window = Window::new(1, &trace);
        graph::with_pool(8, || {
            for block in 0..10_000 {
                let mut expected = [[0.; 2]; BLOCK];
                live.pull(&mut expected);
                front.process(block, 1, Some(block as u64), &mut window);
                tail.process(&mut window, &mut trace, |audio| {
                    assert_eq!(
                        expected.map(|x| x.map(f32::to_bits)),
                        audio.map(|x| x.map(f32::to_bits)),
                        "block {block}"
                    );
                });
            }
        });
        assert_eq!(tail.faults | live.fault_mask(), 0);
    }
}
