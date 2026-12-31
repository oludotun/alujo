//! Driver boundary. The CPAL callback consumes only fixed-size packets.
//! All graph compilation, DSP, measurement JSON and UI locks live elsewhere.
use super::*;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_queue::ArrayQueue;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize};

#[cfg(windows)]
pub mod exclusive;
pub const FRAMES: usize = 128;
pub const DEPTH: usize = 24;
pub struct Packet {
    pub audio: [Stereo; FRAMES],
    pub count: usize,
    pub anchor: Option<usize>,
    pub end_frame: usize,
    pub revision: usize,
    pub submitted: Option<Instant>,
    pub rate: u32,
    pub generation: usize,
    pub last: bool,
}
impl Default for Packet {
    fn default() -> Self {
        Self {
            audio: [[0.; 2]; FRAMES],
            count: 0,
            anchor: None,
            end_frame: 0,
            revision: 0,
            submitted: None,
            rate: 48000,
            generation: 0,
            last: false,
        }
    }
}
// One writer per stream. The reporter skips a busy or superseded snapshot.
#[derive(Default)]
struct Clock {
    version: AtomicUsize,
    generation: AtomicUsize,
    frame: AtomicUsize,
    time: AtomicU64,
}
impl Clock {
    fn publish(&self, generation: usize, frame: usize) {
        use std::sync::atomic::Ordering::SeqCst;
        self.version.fetch_add(1, SeqCst);
        self.time.store(crate::recording::clock_ns(), SeqCst);
        self.frame.store(frame, SeqCst);
        self.generation.store(generation, SeqCst);
        self.version.fetch_add(1, SeqCst);
    }
}
/// Fixed-size evidence collected only on a short read. All times are
/// monotonic. None means there was no preceding packet or active render.
#[derive(serde::Serialize)]
pub struct Gap {
    time_us: u64,
    callback: usize,
    requested_frames: usize,
    missing_frames: usize,
    since_packet_us: Option<u64>,
    rendering_us: Option<u64>,
    callback_interval_us: Option<u64>,
}
pub struct Bus {
    epoch: Instant,
    rendering: AtomicU64,
    ready: AtomicU64,
    pub gaps: ArrayQueue<Gap>,
    clock: Clock,
    pub queue: ArrayQueue<Packet>,
    pub feeder: std::sync::OnceLock<thread::Thread>,
    pub applied: AtomicUsize,
    pub edit_callback_us: AtomicUsize,
    pub estimated_output_us: AtomicUsize,
    pub gap_frames: AtomicUsize,
    pub silence: AtomicUsize,
    pub generation: AtomicUsize,
    pub playing: AtomicBool,
    pub done: AtomicBool,
    pub volume: AtomicU32,
    pub frame: AtomicUsize,
    pub callbacks: AtomicUsize,
    pub frames: AtomicUsize,
    pub buffer: AtomicUsize,
    pub min_buffer: AtomicUsize,
    pub max_buffer: AtomicUsize,
    pub starved: AtomicUsize,
    pub deadlines: AtomicUsize,
    pub allocations: AtomicU64,
    pub max_time: AtomicUsize,
    pub failed: AtomicBool,
    pub latency: AtomicUsize,
    pub stream_us: AtomicUsize,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            clock: Clock::default(),
            epoch: Instant::now(),
            rendering: AtomicU64::new(0),
            ready: AtomicU64::new(0),
            gaps: ArrayQueue::new(12),
            queue: ArrayQueue::new(DEPTH),
            feeder: Default::default(),
            applied: AtomicUsize::new(0),
            edit_callback_us: AtomicUsize::new(0),
            estimated_output_us: AtomicUsize::new(0),
            gap_frames: AtomicUsize::new(0),
            silence: AtomicUsize::new(0),
            generation: AtomicUsize::new(1),
            playing: AtomicBool::new(false),
            done: AtomicBool::new(false),
            volume: AtomicU32::new(0.65f32.to_bits()),
            frame: AtomicUsize::new(0),
            callbacks: AtomicUsize::new(0),
            frames: AtomicUsize::new(0),
            buffer: AtomicUsize::new(0),
            min_buffer: AtomicUsize::new(usize::MAX),
            max_buffer: AtomicUsize::new(0),
            starved: AtomicUsize::new(0),
            deadlines: AtomicUsize::new(0),
            allocations: AtomicU64::new(0),
            max_time: AtomicUsize::new(0),
            failed: AtomicBool::new(false),
            latency: AtomicUsize::new(0),
            stream_us: AtomicUsize::new(0),
        }
    }
}
impl Bus {
    pub fn anchor(&self) -> Option<[u64; 2]> {
        use std::sync::atomic::Ordering::SeqCst;
        let c = &self.clock;
        let v = c.version.load(SeqCst);
        let pair = [c.time.load(SeqCst), c.frame.load(SeqCst) as u64];
        (v.is_multiple_of(2)
            && pair[0] != 0
            && c.generation.load(SeqCst) == self.generation.load(SeqCst)
            && c.version.load(SeqCst) == v)
            .then_some(pair)
    }
    fn micros(&self) -> u64 {
        self.epoch.elapsed().as_micros() as u64 + 1
    }
    pub fn begin_packet(&self) {
        self.rendering.store(self.micros(), Release);
    }
    pub fn end_packet(&self) {
        self.ready.store(self.micros(), Release);
        self.cancel_packet();
    }
    pub fn cancel_packet(&self) {
        self.rendering.store(0, Release);
    }
    pub fn clear(&self) {
        self.ready.store(0, Release);
        self.playing.store(false, Release);
        self.generation.fetch_add(1, AcqRel);
        while self.queue.pop().is_some() {}
        self.done.store(false, Release);
    }
    pub fn gain(&self) -> f32 {
        f32::from_bits(self.volume.load(Relaxed))
    }
}
/// CPAL may ask for partial or multiple 128-frame packets. Retain the
/// unread portion exactly, and invalidate it on stop, locate or replacement.
#[derive(Default)]
struct Reader {
    previous: Option<Instant>,
    packet: Packet,
    index: usize,
    zeros: usize,
}
impl Reader {
    fn read<T: cpal::Sample + cpal::FromSample<f32>>(
        &mut self,
        bus: &Bus,
        out: &mut [T],
        channels: usize,
    ) {
        let _fp = alujo_dsp::environment::AudioFp::enter();
        let generation = bus.generation.load(Acquire);
        out.fill(T::EQUILIBRIUM);
        if !bus.playing.load(Acquire) || bus.done.load(Acquire) {
            return;
        }
        let now = Instant::now();
        let previous = self.previous.replace(now);
        let mut rendered = 0;
        let mut longest = 0;
        let gain = bus.gain();
        let out_size = out.len() / channels;
        for dst in out.chunks_exact_mut(channels) {
            if self.packet.generation != generation || self.index == self.packet.count {
                if bus.generation.load(Acquire) != generation {
                    break;
                }
                let Some(packet) = bus.queue.pop() else {
                    if bus.playing.load(Acquire) {
                        let time_us = bus.micros();
                        let age = |then| (then != 0).then_some(time_us.saturating_sub(then));
                        let missing_frames = out_size - rendered;
                        bus.gaps.force_push(Gap {
                            time_us,
                            callback: bus.callbacks.load(Relaxed) + 1,
                            requested_frames: out_size,
                            missing_frames,
                            since_packet_us: age(bus.ready.load(Acquire)),
                            rendering_us: age(bus.rendering.load(Acquire)),
                            callback_interval_us: previous
                                .map(|t| now.duration_since(t).as_micros() as u64),
                        });
                        bus.gap_frames.fetch_add(missing_frames, Relaxed);
                        bus.starved.fetch_add(1, Release);
                    }
                    break;
                };
                self.packet = packet;
                self.index = 0;
                if self.packet.generation != generation {
                    break;
                }
            }
            if self.packet.count == 0 {
                bus.done.store(true, Release);
                break;
            }
            if rendered == 0
                && let Some(start) = self.packet.anchor
            {
                bus.clock.publish(generation, start + self.index);
            }
            if self.index == 0 && self.packet.revision != bus.applied.load(Relaxed) {
                if AUDIT && let Some(at) = self.packet.submitted {
                    let delay = at.elapsed().as_micros() as usize;
                    bus.edit_callback_us.store(delay, Relaxed);
                    let driver = bus.latency.load(Relaxed);
                    let offset = rendered * 1_000_000 / self.packet.rate as usize;
                    let estimate = if driver == 0 {
                        0
                    } else {
                        delay + driver + offset
                    };
                    bus.estimated_output_us.store(estimate, Relaxed);
                }
                bus.applied.store(self.packet.revision, Release);
            }
            let frame = self.packet.audio[self.index];
            if AUDIT {
                if frame == [0.; 2] {
                    self.zeros = self.zeros.saturating_add(1);
                    longest = longest.max(self.zeros);
                } else {
                    self.zeros = 0;
                }
            }
            if channels == 1 {
                dst[0] = T::from_sample(((frame[0] + frame[1]) * 0.5 * gain).clamp(-1., 1.))
            } else {
                for c in 0..2 {
                    dst[c] = T::from_sample((frame[c] * gain).clamp(-1., 1.))
                }
            }
            self.index += 1;
            rendered += 1;
            if self.index == self.packet.count && bus.generation.load(Acquire) == generation {
                bus.frame.store(self.packet.end_frame, Release);
                if self.packet.last {
                    bus.done.store(true, Release);
                    break;
                }
            }
        }
        if AUDIT {
            bus.silence.fetch_max(longest, Relaxed);
        }
        bus.frames.fetch_add(rendered, Relaxed);
        if let Some(feeder) = bus.feeder.get() {
            feeder.unpark()
        }
    }
    fn callback<T: cpal::Sample + cpal::FromSample<f32>>(
        &mut self,
        bus: &Bus,
        out: &mut [T],
        channels: usize,
        rate: u32,
    ) {
        let start = Instant::now();
        let allocation = audit(|| self.read(bus, out, channels));
        bus.observe(start, allocation, out.len() / channels, rate);
    }
}
impl Bus {
    fn observe(&self, start: Instant, allocations: u64, n: usize, rate: u32) {
        self.allocations.fetch_add(allocations, Relaxed);
        self.buffer.store(n, Relaxed);
        self.min_buffer.fetch_min(n, Relaxed);
        self.max_buffer.fetch_max(n, Relaxed);
        self.callbacks.fetch_add(1, Relaxed);
        let ns = start.elapsed().as_nanos() as usize;
        self.max_time.fetch_max(ns, Relaxed);
        if ns as u64 * rate as u64 > n as u64 * 1_000_000_000 {
            self.deadlines.fetch_add(1, Relaxed);
        }
    }
}

fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    bus: Arc<Bus>,
) -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    let rate = config.sample_rate;
    let errors = bus.clone();
    let mut reader = Reader::default();
    device
        .build_output_stream(
            config,
            move |samples: &mut [T], info: &cpal::OutputCallbackInfo| {
                let stamp = info.timestamp();
                if let Some(latency) = stamp.playback.checked_duration_since(stamp.callback) {
                    bus.latency.store(latency.as_micros() as usize, Relaxed);
                }
                reader.callback(&bus, samples, channels, rate);
            },
            move |_| errors.failed.store(true, Release),
            None,
        )
        .map_err(|e| e.to_string())
}
fn label(host: &cpal::Host, device: &cpal::Device) -> String {
    format!(
        "{} · {}",
        host.id().name(),
        device
            .description()
            .map(|x| x.to_string())
            .unwrap_or_default()
    )
}
pub fn is_dedicated(label: &str) -> bool {
    label.starts_with("WASAPI exclusive · ") || label.starts_with("ASIO · ")
}
pub fn names(scan_asio: bool) -> Vec<String> {
    let mut out = vec![String::from("System default")];
    // An ASIO scan loads native drivers. Only do so on explicit request.
    for host in cpal::available_hosts()
        .into_iter()
        .filter(|id| scan_asio || id.name() != "ASIO")
        .filter_map(|id| cpal::host_from_id(id).ok())
    {
        if let Ok(devices) = host.output_devices() {
            for d in devices {
                out.push(label(&host, &d));
            }
        }
    }
    #[cfg(windows)]
    for item in exclusive::capabilities(48000) {
        if let Some(label) = item["name"].as_str() {
            out.push(label.to_string())
        }
    }
    out
}
pub struct Output {
    _stream: Option<cpal::Stream>,
    #[cfg(windows)]
    _exclusive: Option<exclusive::Driver>,
    pub label: Arc<str>,
    pub rate: u32,
}
impl Output {
    pub fn open(choice: &str, rate: u32, frames: u32, bus: &Arc<Bus>) -> Result<Self, String> {
        #[cfg(windows)]
        if let Some(name) = choice.strip_prefix(exclusive::PREFIX) {
            return Ok(Self {
                _stream: None,
                _exclusive: Some(exclusive::open(name, rate, frames, bus)?),
                label: choice.into(),
                rate,
            });
        }
        let (host, device) = if choice == "System default" {
            let h = cpal::default_host();
            let d = h.default_output_device().ok_or("No default audio output")?;
            (h, d)
        } else {
            cpal::available_hosts()
                .into_iter()
                .filter(|id| {
                    choice
                        .split_once(" · ")
                        .is_some_and(|(h, _)| h == id.name())
                })
                .filter_map(|id| cpal::host_from_id(id).ok())
                .find_map(|h| {
                    let d = h.output_devices().ok()?.find(|d| label(&h, d) == choice)?;
                    Some((h, d))
                })
                .ok_or("Output is disconnected. Waiting for reconnection.")?
        };
        let label = label(&host, &device);
        let default = device.default_output_config().map_err(|e| e.to_string())?;
        let mut cfg = default.config();
        cfg.sample_rate = rate;
        cfg.buffer_size = cpal::BufferSize::Fixed(frames);
        let open = |config| match default.sample_format() {
            cpal::SampleFormat::F32 => stream::<f32>(&device, config, bus.clone()),
            cpal::SampleFormat::I16 => stream::<i16>(&device, config, bus.clone()),
            cpal::SampleFormat::U16 => stream::<u16>(&device, config, bus.clone()),
            cpal::SampleFormat::I24 => stream::<cpal::I24>(&device, config, bus.clone()),
            cpal::SampleFormat::I32 => stream::<i32>(&device, config, bus.clone()),
            _ => Err("Unsupported output format".into()),
        };
        let stream = open(cfg)
            .or_else(|_| {
                cfg.buffer_size = cpal::BufferSize::Default;
                open(cfg)
            })
            .or_else(|_| {
                cfg = default.config();
                open(cfg)
            })?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            _stream: Some(stream),
            #[cfg(windows)]
            _exclusive: None,
            label: label.into(),
            rate: cfg.sample_rate,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn packet(bus: &Bus, start: usize, n: usize, last: bool) {
        let mut p = Packet {
            count: n,
            generation: bus.generation.load(Acquire),
            last,
            anchor: Some(start),
            end_frame: start + n,
            ..Default::default()
        };
        for i in 0..n {
            p.audio[i] = [((i + start) % 117) as f32 / 128.; 2]
        }
        assert!(bus.queue.push(p).is_ok())
    }
    #[test]
    fn shared_reserve_survives_delayed_refills_without_skipping_audio() {
        // At 48 kHz a 480-frame callback can leave 96 frames in Reader.
        // Model a delayed wake, then a long render after one more packet.
        for (prior_underruns, periods, extra) in [(0, 3, 0), (2, 4, 1)] {
            let mut feeder = Feeder::new();
            feeder.project = Arc::new(Project {
                sample_rate: 48000,
                ..Default::default()
            });
            feeder.playing = true;
            let bus = &feeder.bus;
            bus.buffer.store(480, Relaxed);
            bus.max_buffer.store(1056, Relaxed);
            bus.latency.store(32_000, Relaxed);
            bus.volume.store(1f32.to_bits(), Relaxed);
            bus.frames.store(48000 * 60, Relaxed);
            bus.starved.store(prior_underruns, Relaxed);
            bus.playing.store(true, Release);
            let mut reader = Reader::default();
            packet(bus, 0, FRAMES, false);
            reader.read(bus, &mut [0f32; 64], 2);
            let reserve = feeder.prime_depth();
            for i in 1..=reserve {
                packet(bus, i * FRAMES, FRAMES, false);
            }
            let mut out = [0f32; 960];
            for period in 0..periods {
                reader.callback(bus, &mut out, 2, 48000);
                if period == 0 && extra != 0 {
                    packet(bus, (reserve + 1) * FRAMES, FRAMES, false);
                }
            }
            eprintln!(
                "{reserve} queued packets, {periods} callbacks, {} underruns, {} frames missing",
                bus.starved.load(Relaxed) - prior_underruns,
                bus.gap_frames.load(Relaxed)
            );
            assert_eq!(bus.gap_frames.load(Relaxed), 0);
            assert_eq!(bus.starved.load(Relaxed), prior_underruns);
            assert_eq!(bus.allocations.load(Relaxed), 0);
            for (i, pair) in out.chunks_exact(2).enumerate() {
                let sample = ((32 + (periods - 1) * 480 + i) % 117) as f32 / 128.;
                assert_eq!(pair, [sample; 2]);
            }
        }
    }

    #[test]
    fn boundaries_are_gapless_and_driver_does_not_allocate() {
        let bus = Bus::default();
        bus.volume.store(1f32.to_bits(), Relaxed);
        let mut reader = Reader::default();
        for i in 0..12 {
            packet(&bus, i * 117, 117, i == 11)
        }
        bus.playing.store(true, Release);
        let mut out = [0f32; 1024];
        let mut i = 0;
        for size in [17, 128, 127, 131, 480, 512, 16] {
            reader.callback(&bus, &mut out[..size * 2], 2, 48000);
            if i < 12 * 117 {
                assert_eq!(bus.anchor().unwrap()[1], i as u64);
            }
            for f in out[..size * 2].chunks_exact(2) {
                let x = if i < 12 * 117 {
                    (i % 117) as f32 / 128.
                } else {
                    0.
                };
                assert_eq!(f, [x, x]);
                i += 1;
            }
        }
        assert!(bus.done.load(Relaxed));
        assert_eq!(bus.starved.load(Relaxed), 0);
        assert_eq!(bus.allocations.load(Relaxed), 0);
        assert_eq!(bus.min_buffer.load(Relaxed), 16);
        assert_eq!(bus.max_buffer.load(Relaxed), 512);
    }
    #[test]
    fn muted_probe_counts_pre_gain_silence_across_callbacks_and_queue_gaps_separately() {
        let bus = Bus::default();
        bus.volume.store(0f32.to_bits(), Relaxed);
        bus.playing.store(true, Release);
        let mut reader = Reader::default();
        let mut packet = Packet {
            submitted: Some(Instant::now()),
            revision: 7,
            generation: bus.generation.load(Acquire),
            count: FRAMES,
            audio: [[0.2; 2]; FRAMES],
            ..Default::default()
        };
        packet.audio[23..99].fill([0.; 2]);
        assert!(bus.queue.push(packet).is_ok());
        let mut output = [1f32; 300];
        reader.callback(&bus, &mut output[..100], 2, 48000);
        assert_eq!(bus.applied.load(Acquire), 7);
        assert_eq!(bus.silence.load(Relaxed), 27);
        reader.callback(&bus, &mut output[100..], 2, 48000);
        assert_eq!(bus.silence.load(Relaxed), 76);
        assert_eq!(bus.starved.load(Relaxed), 1);
        assert_eq!(bus.gap_frames.load(Relaxed), 22);
        let gap = bus.gaps.pop().unwrap();
        assert_eq!(
            (gap.callback, gap.requested_frames, gap.missing_frames),
            (2, 100, 22)
        );
        assert!(gap.callback_interval_us.is_some());
        assert!(output.iter().all(|v| *v == 0.));
        assert_eq!(bus.allocations.load(Relaxed), 0);
    }
    #[test]
    fn callback_source_rejects_waits_and_standard_locks() {
        // Keep blocking code in the driver setup and feeder, outside the RT
        // methods. This guards application code, not foreign driver internals.
        let shared = include_str!("output.rs").split("fn label(").next().unwrap();
        let exclusive = include_str!("output/exclusive.rs")
            .split("event.wait_for_event(500)?;")
            .nth(1)
            .unwrap();
        for source in [shared, exclusive] {
            let compact = source.split_whitespace().collect::<String>();
            for token in [
                "Mutex",
                "RwLock",
                "Condvar",
                ".lock(",
                ".try_lock(",
                ".recv(",
                ".send(",
                ".join(",
                "thread::sleep(",
                "thread::park(",
                ".wait(",
            ] {
                assert!(
                    !compact.contains(token),
                    "Forbidden callback synchronization: {token}"
                );
            }
        }
    }
    #[test]
    fn new_generation_discards_unread_audio_and_counts_starvation() {
        let bus = Bus::default();
        let mut reader = Reader::default();
        packet(&bus, 45, 128, false);
        bus.playing.store(true, Release);
        let mut out = [0f32; 64];
        reader.callback(&bus, &mut out, 2, 48000);
        bus.clear();
        packet(&bus, 0, 10, false);
        bus.playing.store(true, Release);
        reader.callback(&bus, &mut out, 2, 48000);
        assert_eq!(out[0], 0.);
        assert_eq!(bus.starved.load(Relaxed), 1);
        assert!(out[20..].iter().all(|v| *v == 0.));
    }
}
