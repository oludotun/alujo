//! The lightweight device callback never waits for the control thread or child.
//! Record the native bus independently of the plugin return and monitor mute.
use alujo_dsp::environment::AudioFp;
use alujo_kernel::{
    pcm_hash,
    phase0::{Live, Settings, render},
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicUsize, Ordering::*},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct Stats {
    frames: AtomicUsize,
    errors: AtomicUsize,
    faults: AtomicU32,
    blocks: AtomicUsize,
    peak_us: AtomicUsize,
    min_frames: AtomicUsize,
    max_frames: AtomicUsize,
    overruns: AtomicUsize,
    gaps: AtomicUsize,
    startup_gaps: AtomicUsize,
    gap_samples: [AtomicUsize; 16],
    gap_lengths: [AtomicUsize; 16],
    callbacks: AtomicUsize,
    sent: AtomicUsize,
    received: AtomicUsize,
}
pub struct Playback {
    stream: cpal::Stream,
    state: Arc<Stats>,
    packet: Arc<[AtomicU32]>,
    capture: Arc<[AtomicU32]>,
    rate: u32,
}
fn buffer(n: usize) -> Arc<[AtomicU32]> {
    (0..n).map(|_| AtomicU32::new(0)).collect()
}
// A cancellation controller may observe counters. It never owns the
// stream or any of the plugin return buffers.
pub struct Progress(Arc<Stats>);
impl Progress {
    pub fn callbacks(&self) -> usize {
        self.0.callbacks.load(Acquire)
    }
    pub fn advance(&self) -> usize {
        let before = self.callbacks();
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.callbacks() == before {
            assert!(Instant::now() < deadline, "native audio stalled");
            std::thread::sleep(Duration::from_millis(1));
        }
        self.callbacks()
    }
}
impl Playback {
    pub fn progress(&self) -> Progress {
        Progress(self.state.clone())
    }
    pub fn start(audible: bool, seconds: usize) -> Self {
        let device = cpal::default_host()
            .default_output_device()
            .expect("no output device");
        let config = device.default_output_config().unwrap();
        assert_eq!(config.sample_format(), cpal::SampleFormat::F32);
        let config = config.config();
        let rate = config.sample_rate;
        let channels = config.channels as usize;
        assert!(channels >= 2);
        let mut live = Live::new(rate, true);
        let limit = rate as usize * seconds;
        let capture = buffer(limit * 2);
        let record = capture.clone();
        let packet = buffer(256);
        let wet = packet.clone();
        let state = Arc::new(Stats {
            min_frames: AtomicUsize::new(usize::MAX),
            ..Default::default()
        });
        let s = state.clone();
        let errors = state.clone();
        let mut cursor = 0;
        let mut last = None;
        let mut previous = 0;
        let mut offset = 0;
        // Prime the device with silence for at least 250 ms. Do not start the
        // song or allow a host experiment until a full audio callback follows.
        let mut prime = rate as usize / 4;
        let stream = device
            .build_output_stream(
                config,
                move |output: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    let started = Instant::now();
                    let _guard = AudioFp::enter();
                    let stamp = info.timestamp().playback;
                    if let Some(old) = last {
                        let elapsed = stamp.duration_since(old).as_secs_f64() * rate as f64;
                        if elapsed > previous as f64 + rate as f64 * 0.002 {
                            let j = if prime > 0 {
                                s.startup_gaps.fetch_add(1, Relaxed);
                                usize::MAX
                            } else {
                                s.gaps.fetch_add(1, Relaxed)
                            };
                            if j < 16 {
                                s.gap_samples[j].store(cursor, Relaxed);
                                s.gap_lengths[j]
                                    .store((elapsed - previous as f64) as usize, Relaxed);
                            }
                        }
                    }
                    last = Some(stamp);
                    previous = output.len() / channels;
                    output.fill(0.);
                    if prime > 0 {
                        prime = prime.saturating_sub(previous);
                        return;
                    }
                    if cursor >= limit {
                        return;
                    }
                    let mut scratch = [[0.; 2]; 1024];
                    let active_frames = previous.min(limit - cursor);
                    for chunk in
                        output[..active_frames * channels].chunks_mut(scratch.len() * channels)
                    {
                        let dry_frames = &mut scratch[..chunk.len() / channels];
                        live.pull(dry_frames);
                        for (frame, dry) in chunk.chunks_exact_mut(channels).zip(dry_frames) {
                            let active = s.received.load(Relaxed) != s.sent.load(Acquire);
                            for ch in 0..2 {
                                frame[ch] = dry[ch];
                                record[2 * cursor + ch].store(frame[ch].to_bits(), Relaxed);
                                if active {
                                    frame[ch] += f32::from_bits(wet[2 * offset + ch].load(Relaxed));
                                }
                            }
                            if active {
                                offset += 1;
                                if offset == 128 {
                                    offset = 0;
                                    s.received.fetch_add(1, Release);
                                }
                            }
                            cursor += 1;
                        }
                    }
                    if !audible {
                        output.fill(0.);
                    }
                    s.blocks.store(live.blocks_rendered(), Relaxed);
                    s.faults.store(live.fault_mask(), Relaxed);
                    s.min_frames.fetch_min(previous, Relaxed);
                    s.max_frames.fetch_max(previous, Relaxed);
                    let elapsed = started.elapsed();
                    s.peak_us.fetch_max(elapsed.as_micros() as usize, Relaxed);
                    if elapsed.as_secs_f64() * rate as f64 > previous as f64 {
                        s.overruns.fetch_add(1, Relaxed);
                    }
                    s.frames.store(cursor, Release);
                    s.callbacks.fetch_add(1, Release);
                },
                move |_err| {
                    errors.errors.fetch_add(1, Relaxed);
                },
                None,
            )
            .unwrap();
        stream.play().unwrap();
        let this = Self {
            stream,
            state,
            packet,
            capture,
            rate,
        };
        this.wait_for_callback();
        this
    }
    pub fn submit(&self, b: &[[f32; 128]; 2]) {
        self.wait_for_mix();
        for i in 0..128 {
            for (ch, channel) in b.iter().enumerate() {
                self.packet[i * 2 + ch].store(channel[i].to_bits(), Relaxed);
            }
        }
        self.state.sent.fetch_add(1, Release);
    }
    fn wait(&self, ready: impl Fn() -> bool, seconds: u64) {
        let t = Instant::now();
        while !ready() {
            assert!(t.elapsed() < Duration::from_secs(seconds), "audio stalled");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    pub fn wait_for_callback(&self) {
        let n = self.state.callbacks.load(Acquire);
        self.wait(|| self.state.callbacks.load(Acquire) > n, 5)
    }
    pub fn wait_for_mix(&self) {
        self.wait(
            || self.state.sent.load(Acquire) == self.state.received.load(Acquire),
            5,
        );
    }
    pub fn finish(self, full: bool) {
        if full {
            self.wait(
                || self.state.frames.load(Acquire) >= self.capture.len() / 2,
                75,
            );
        }
        drop(self.stream);
        let frames = self.state.frames.load(Acquire).min(self.capture.len() / 2);
        let samples: Vec<[f32; 2]> = self
            .capture
            .chunks_exact(2)
            .take(frames)
            .map(|x| std::array::from_fn(|i| f32::from_bits(x[i].load(Relaxed))))
            .collect();
        let hash = pcm_hash(self.rate, &samples).to_string();
        // Only render the independent reference after the stream has stopped.
        let expected = {
            let dry = render(
                Settings {
                    rate: self.rate,
                    workers: 1,
                    device: 441,
                    simd: false,
                },
                frames,
                &mut Default::default(),
            );
            pcm_hash(self.rate, &dry).to_string()
        };
        println!(
            "rate={} frames={frames} callbacks={} errors={} gaps_over_2ms={} plugin_blocks={} hash={hash}",
            self.rate,
            self.state.callbacks.load(Acquire),
            self.state.errors.load(Relaxed),
            self.state.gaps.load(Relaxed),
            self.state.received.load(Acquire)
        );
        println!(
            "silent_preroll_gaps={} gap_frame_offsets={:?} excess_frames={:?}",
            self.state.startup_gaps.load(Relaxed),
            self.state.gap_samples,
            self.state.gap_lengths
        );
        let blocks = self.state.blocks.load(Acquire);
        let faults = self.state.faults.load(Relaxed);
        let overruns = self.state.overruns.load(Relaxed);
        println!(
            "live_blocks={blocks} min_frames={} max_frames={} peak_callback_us={} overruns={overruns} node_faults={faults} offline_hash={expected}",
            self.state.min_frames.load(Relaxed),
            self.state.max_frames.load(Relaxed),
            self.state.peak_us.load(Relaxed)
        );
        assert_eq!(blocks, frames.div_ceil(alujo_kernel::BLOCK));
        assert_eq!(faults, 0);
        assert_eq!(overruns, 0);
        assert_eq!(hash, expected);
        assert_eq!(self.state.errors.load(Relaxed), 0);
        assert_eq!(
            self.state.gaps.load(Relaxed),
            0,
            "playback timing discontinuity"
        );
    }
}
