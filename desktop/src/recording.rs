//! Standalone dry inputs. No stream is opened by enumeration or arming.
//! One queue slot holds the same frame from every armed input. They cannot drift
//! apart on overflow. The writer stops at the first fault and retains the prefix.
mod disk;
pub mod monitor;
pub mod sessions;
use cpal::{
    SampleFormat as Format,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use crossbeam_queue::ArrayQueue;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{
            AtomicBool, AtomicU8, AtomicU64,
            Ordering::{AcqRel, Acquire, Relaxed, Release},
        },
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct Input {
    pub label: String,
    id: cpal::DeviceId,
    config: cpal::SupportedStreamConfig,
}
impl Input {
    pub fn channels(&self) -> usize {
        self.config.channels() as usize
    }
    pub fn rate(&self) -> u32 {
        self.config.sample_rate()
    }
}

/// Restrict the list to exact-rate configurations. ASIO probing loads native drivers.
pub fn inputs(rate: u32, asio: bool) -> Vec<Input> {
    let mut list = vec![];
    for id in cpal::available_hosts()
        .into_iter()
        .filter(|h| asio || h.name() != "ASIO")
    {
        let Ok(host) = cpal::host_from_id(id) else {
            continue;
        };
        let Ok(devices) = host.input_devices() else {
            continue;
        };
        for device in devices {
            let (Ok(id), Ok(name), Ok(options)) = (
                device.id(),
                device.description(),
                device.supported_input_configs(),
            ) else {
                continue;
            };
            let config = options
                .filter_map(|r| r.try_with_sample_rate(rate))
                .filter(|c| {
                    c.channels() > 0
                        && matches!(
                            c.sample_format(),
                            Format::F32
                                | Format::I16
                                | Format::I24
                                | Format::I32
                                | Format::U16
                                | Format::F64
                        )
                })
                .max_by_key(|c| {
                    (
                        c.channels(),
                        c.sample_format() == Format::F32,
                        c.sample_format().sample_size(),
                    )
                });
            if let Some(config) = config {
                let label = format!("{} · {} · {} ch", host.id().name(), name, config.channels());
                list.push(Input { label, id, config });
            }
        }
    }
    list
}

// Both processes need the same monotonic origin. Wall-clock adjustments
// must never move audio. Zero means there is no usable timestamp.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn clock_ns() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceCounter(counter: *mut i64) -> i32;
        fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
    }
    let (mut counter, mut frequency) = (0, 0);
    // SAFETY: each call writes one i64 to a live stack slot.
    if unsafe { QueryPerformanceCounter(&mut counter) } == 0
        || unsafe { QueryPerformanceFrequency(&mut frequency) } == 0
        || counter < 0
        || frequency <= 0
    {
        return 0;
    }
    (counter as u128 * 1_000_000_000 / frequency as u128) as u64
}
#[cfg(unix)]
pub(crate) fn clock_ns() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}
#[cfg(not(any(unix, windows)))]
pub(crate) fn clock_ns() -> u64 {
    0
}
fn elapsed_frames(start: u64, end: u64, rate: u32) -> i64 {
    ((i128::from(end) - i128::from(start)) as f64 * f64::from(rate) / 1e9).round() as i64
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Alignment {
    pub frame: i64,
    pub device: String,
    pub buffer: u64,
    #[serde(default)]
    pub shared_event_output: bool,
    pub output_latency: i64,
    pub cycle: Option<[i64; 2]>,
}
impl Alignment {
    fn new(input: u64, rate: u32, status: &serde_json::Value) -> Option<Self> {
        let anchor = &status["callback_anchor"];
        let time = anchor[0].as_u64()?;
        if input == 0
            || time == 0
            || input.abs_diff(time) > 500_000_000
            || status["playing"] != true
            || status["preview"] == true
            || status["rate"].as_u64() != Some(rate.into())
        {
            return None;
        }
        let frame = anchor[1]
            .as_i64()?
            .checked_add(elapsed_frames(time, input, rate))?;
        if !(-192000..=1_000_000_000_000).contains(&frame) {
            return None;
        }
        let mut cycle = None;
        let mut frame = frame;
        if status["loop"] == true {
            let lo = status["cycle"][0].as_i64()?;
            let hi = status["cycle"][1].as_i64()?;
            if lo < 0 || hi <= lo {
                return None;
            }
            frame = lo + (frame - lo).rem_euclid(hi - lo);
            cycle = Some([lo, hi]);
        }
        Some(Self {
            frame,
            cycle,
            device: status["device"].as_str()?.into(),
            buffer: status["buffer"].as_u64()?,
            shared_event_output: status["shared_event_output"] == true,
            output_latency: (status["device_ms"].as_f64()? * f64::from(rate) / 1000.).round()
                as i64,
        })
    }
}
const OVERFLOW: u8 = 1;
const DRIVER: u8 = 2;
const INVALID: u8 = 3;
const SPACE: u8 = 4;
const STALLED: u8 = 5;

#[derive(Default)]
struct Status {
    stop: AtomicBool,
    fault: AtomicU8,
    frames: AtomicU64,
    captured: AtomicU64,
    remaining: AtomicU64,
    monitor: Option<monitor::Direct>,
    seconds: u32,
    discard: AtomicBool,
    first_ns: AtomicU64,
    alignment: std::sync::OnceLock<Alignment>,
    period: AtomicU64,
    latency: AtomicU64,
    punch: Punch,
}
/// F2 and the panel button mark a single range. Use the input's common
/// frame counter, and retain everything outside the range in the raw take.
#[derive(Default)]
struct Punch {
    head: AtomicU64,
    tail: AtomicU64,
    tick: AtomicU64,
}
impl Punch {
    fn mark(&self, frame: u64, tick: i64) {
        let head = self.head.load(Acquire);
        if head == 0 {
            self.tick.store(tick.max(0) as u64, Release);
            self.head.store(frame + 1, Release);
        } else if frame >= head && self.tail.load(Acquire) == 0 {
            self.tail.store(frame, Release);
        }
    }
    fn timing(&self) -> Option<[u64; 3]> {
        let head = self.head.load(Acquire).checked_sub(1)?;
        Some([
            self.tick.load(Acquire),
            head,
            self.tail.load(Acquire).saturating_sub(head),
        ])
    }
}
impl Status {
    fn fail(&self, code: u8) {
        let _ = self.fault.compare_exchange(0, code, AcqRel, Acquire);
    }
    fn issue(&self) -> Option<&'static str> {
        match self.fault.load(Acquire) {
            0 => None,
            OVERFLOW => Some("Input queue full"),
            DRIVER => Some("Input driver error"),
            INVALID => Some("Invalid input samples"),
            SPACE => Some("Less than two minutes of disk space left"),
            _ => Some("Input stopped sending audio"),
        }
    }
}

struct Ring<const N: usize> {
    frames: ArrayQueue<[f32; N]>,
    status: Arc<Status>,
    armed: Vec<usize>,
    channels: usize,
    busy: AtomicBool,
}
impl<const N: usize> Ring<N> {
    fn new(status: Arc<Status>, channels: usize, armed: Vec<usize>, capacity: usize) -> Self {
        Self {
            frames: ArrayQueue::new(capacity),
            armed,
            channels,
            status,
            busy: AtomicBool::new(false),
        }
    }
    fn push<T: cpal::Sample>(&self, src: &[T])
    where
        f32: cpal::FromSample<T>,
    {
        // Once sealed, even a late driver callback cannot append to a finished take.
        if self
            .busy
            .compare_exchange(false, true, Acquire, Relaxed)
            .is_err()
        {
            return;
        }
        if !src.len().is_multiple_of(self.channels) {
            self.status.fail(INVALID);
        } else if !src.is_empty() && self.status.fault.load(Acquire) == 0 {
            let mut accepted = 0;
            self.status
                .period
                .store((src.len() / self.channels) as u64, Relaxed);
            for input in src.chunks_exact(self.channels) {
                let mut frame = [0.; N];
                for (out, &channel) in frame.iter_mut().zip(&self.armed) {
                    *out = input[channel].to_sample::<f32>();
                }
                if !frame.iter().all(|v| v.is_finite()) {
                    self.status.fail(INVALID);
                    break;
                }
                if let Some(m) = &self.status.monitor {
                    m.send(&frame[..self.armed.len()]);
                }
                if self.frames.push(frame).is_err() {
                    self.status.fail(OVERFLOW);
                    break;
                }
                accepted += 1;
            }
            // Publish only complete frames, once per callback. Disk flushing
            // and the drain thread must not move a punch boundary.
            self.status.captured.fetch_add(accepted, Release);
        }
        self.busy.store(false, Release);
    }
    fn seal(&self) {
        while self
            .busy
            .compare_exchange(false, true, Acquire, Relaxed)
            .is_err()
        {
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn drain(&self, takes: &mut disk::Takes) -> std::io::Result<()> {
        let mut count = 0;
        // A finite snapshot ensures that a busy stream cannot prevent checkpointing.
        for _ in 0..self.frames.len() {
            let Some(frame) = self.frames.pop() else {
                break;
            };
            takes.append(&frame[..self.armed.len()])?;
            count += 1;
        }
        self.status.frames.fetch_add(count, Release);
        Ok(())
    }
}

fn stream<T: cpal::SizedSample, const N: usize>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    ring: Arc<Ring<N>>,
) -> Result<cpal::Stream, String>
where
    f32: cpal::FromSample<T>,
{
    let errors = ring.status.clone();
    device
        .build_input_stream(
            config,
            move |src: &[T], info| {
                if !src.is_empty() && ring.status.first_ns.load(Relaxed) == 0 {
                    let first = clock_ns();
                    let time = info.timestamp();
                    if let Some(delay) = time.callback.checked_duration_since(time.capture) {
                        ring.status.latency.store(
                            (delay.as_secs_f64() * config.sample_rate as f64).round() as u64,
                            Relaxed,
                        );
                    }
                    ring.status.first_ns.store(first, Release);
                }
                ring.push(src)
            },
            move |_| errors.fail(DRIVER),
            None,
        )
        .map_err(|e| e.to_string())
}

pub struct Saved {
    pub folder: PathBuf,
    pub frames: u64,
    pub issue: Option<&'static str>,
    pub inputs: Vec<usize>,
}

fn open_input<const N: usize>(input: &Input, ring: &Arc<Ring<N>>) -> Result<cpal::Stream, String> {
    let host = cpal::host_from_id(input.id.host()).map_err(|e| e.to_string())?;
    let device = host
        .device_by_id(&input.id)
        .ok_or("Input disconnected. Rescan devices.")?;
    let config = input.config.config();
    match input.config.sample_format() {
        Format::F32 => stream::<f32, N>(&device, config, ring.clone()),
        Format::F64 => stream::<f64, N>(&device, config, ring.clone()),
        Format::I16 => stream::<i16, N>(&device, config, ring.clone()),
        Format::U16 => stream::<u16, N>(&device, config, ring.clone()),
        Format::I24 => stream::<cpal::I24, N>(&device, config, ring.clone()),
        Format::I32 => stream::<i32, N>(&device, config, ring.clone()),
        _ => Err("Unsupported input format".into()),
    }
}
fn capture<const N: usize>(
    root: &Path,
    input: Input,
    armed: Vec<usize>,
    status: Arc<Status>,
    plan: monitor::Plan,
) -> Result<Saved, String> {
    let rate = input.rate();
    let ring = Arc::new(Ring::<N>::new(
        status.clone(),
        input.channels(),
        armed,
        rate as usize * 10,
    ));
    let stream = open_input(&input, &ring)?;
    let mut takes = if status.seconds == 0 {
        Some(
            disk::Takes::create(root, &input.label, rate, &ring.armed)
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    let mut history = monitor::History::new(rate, status.seconds, ring.armed.len())?;
    let routes = plan.routes.clone();
    let _output = if status.monitor.is_some() {
        Some(monitor::open(rate, status.clone(), plan)?)
    } else {
        None
    };
    let drain =
        |takes: &mut Option<disk::Takes>, history: &mut monitor::History| -> Result<(), String> {
            if let Some(files) = takes {
                ring.drain(files).map_err(|e| e.to_string())?;
            } else {
                for _ in 0..ring.frames.len() {
                    if let Some(frame) = ring.frames.pop() {
                        history.push(&frame[..ring.armed.len()]);
                    }
                }
                status.frames.store(history.frames() as u64, Release);
            }
            Ok(())
        };
    stream.play().map_err(|e| e.to_string())?;
    let mut last = Instant::now();
    let mut activity = last;
    while !status.stop.load(Acquire) && status.issue().is_none() {
        // The retained frame count plateaus when retrospective history fills.
        // Only a lack of new samples indicates a stalled driver.
        let arrived = !ring.frames.is_empty();
        drain(&mut takes, &mut history)?;
        if arrived {
            activity = Instant::now();
        } else if activity.elapsed() > Duration::from_secs(3) {
            status.fail(STALLED);
        }
        if let Some(takes) = takes.as_mut()
            && last.elapsed() >= Duration::from_millis(200)
        {
            last = Instant::now();
            let seconds = takes.checkpoint().map_err(|e| e.to_string())?;
            status.remaining.store(seconds, Release);
            if seconds < 120 {
                status.fail(SPACE);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    ring.seal();
    drop(stream);
    drain(&mut takes, &mut history)?;
    let issue = status.issue();
    let mut takes = match takes {
        Some(files) => files,
        None => {
            if status.discard.load(Acquire) || history.frames() == 0 {
                return Err("No buffered audio saved".into());
            }
            let mut files = disk::Takes::create(root, &input.label, rate, &ring.armed)
                .map_err(|e| e.to_string())?;
            for frame in history.iter() {
                files.append(frame).map_err(|e| e.to_string())?;
            }
            files
        }
    };
    takes
        .timing(
            status.period.load(Relaxed),
            status.latency.load(Relaxed),
            status.punch.timing(),
            status.alignment.get(),
            &routes,
        )
        .map_err(|e| e.to_string())?;
    let folder = takes.finish(issue).map_err(|e| e.to_string())?;
    Ok(Saved {
        folder,
        issue,
        frames: status.frames.load(Acquire),
        inputs: ring.armed.iter().map(|i| i + 1).collect(),
    })
}

pub struct Recorder {
    rate: u32,
    status: Arc<Status>,
    worker: Option<JoinHandle<Result<Saved, String>>>,
}
fn validate(rate: u32, channels: usize, armed: &[usize]) -> Result<(), String> {
    if !(8000..=192000).contains(&rate)
        || !(1..=32).contains(&armed.len())
        || armed
            .iter()
            .enumerate()
            .any(|(i, c)| *c >= channels || armed[..i].contains(c))
    {
        return Err("Choose 1–32 distinct available inputs at 8–192 kHz.".into());
    }
    Ok(())
}
impl Recorder {
    /// Zero-based input indices. Only this explicit action opens the microphone.
    pub fn start(root: PathBuf, input: Input, armed: Vec<usize>) -> Result<Self, String> {
        Self::configured(root, input, armed, 0, 0, monitor::Plan::default())
    }
    pub fn configured(
        root: PathBuf,
        input: Input,
        armed: Vec<usize>,
        seconds: u32,
        monitor: u8,
        plan: monitor::Plan,
    ) -> Result<Self, String> {
        validate(input.rate(), input.channels(), &armed)?;
        monitor::capacity(input.rate(), seconds, armed.len())?;
        let status = Arc::new(Status {
            seconds,
            monitor: (monitor != 0).then(|| monitor::Direct::new(input.rate(), monitor)),
            ..Default::default()
        });
        let rate = input.rate();
        let state = status.clone();
        let worker = thread::Builder::new()
            .name("take-writer".into())
            .spawn(move || match armed.len() {
                1 => capture::<1>(&root, input, armed, state, plan),
                2 => capture::<2>(&root, input, armed, state, plan),
                3..=4 => capture::<4>(&root, input, armed, state, plan),
                5..=8 => capture::<8>(&root, input, armed, state, plan),
                9..=16 => capture::<16>(&root, input, armed, state, plan),
                _ => capture::<32>(&root, input, armed, state, plan),
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            rate,
            status,
            worker: Some(worker),
        })
    }
    pub fn follow(&self, status: &serde_json::Value) {
        if self.status.seconds == 0
            && self.status.alignment.get().is_none()
            && let Some(a) = Alignment::new(self.status.first_ns.load(Acquire), self.rate, status)
        {
            let _ = self.status.alignment.set(a);
        }
    }
    pub fn playing(&self, playing: bool) {
        if let Some(m) = &self.status.monitor {
            m.update(playing, self.status.seconds == 0);
        }
    }
    pub fn discard(&self) {
        self.status.discard.store(true, Release);
        self.stop();
    }
    pub fn punch(&self, tick: i64) {
        if self.status.seconds == 0 && !self.status.stop.load(Acquire) {
            self.status
                .punch
                .mark(self.status.captured.load(Acquire), tick);
        }
    }
    pub fn marked(&self) -> Option<[u64; 3]> {
        self.status.punch.timing()
    }
    pub fn progress(&self) -> (u64, u64) {
        (
            self.status.frames.load(Acquire),
            self.status.remaining.load(Acquire),
        )
    }
    pub fn stop(&self) {
        self.status.stop.store(true, Release);
    }
    pub fn poll(&mut self) -> Option<Result<Saved, String>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.worker
                .take()?
                .join()
                .unwrap_or_else(|_| Err("Recording worker failed".into())),
        )
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        self.discard();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod audit;
#[cfg(test)]
mod tests;
