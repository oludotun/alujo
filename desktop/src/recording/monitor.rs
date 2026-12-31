//! Local monitoring never goes through the compensated playback graph.
use super::*;
use alujo_kernel::engine::{MonitorEffect, insert_latency};
use alujo_studio::model::{Device, Project};
use std::collections::VecDeque;

/// Snapshot insert settings on arm. No sends, automation, sidechains or PDC.
#[derive(Default)]
pub struct Plan {
    pub(super) routes: Vec<String>,
    chains: Vec<Vec<Device>>,
    bpm: f64,
    pub bypassed: Vec<String>,
    pub delay: usize,
}
impl Plan {
    pub fn dry(&mut self) {
        self.chains.clear();
        self.delay = 0;
        self.bypassed.clear();
    }
    pub fn from_tracks(p: &Project, routes: &[String], limit_ms: f64) -> Self {
        let rate = p.sample_rate as f64;
        let limit = (rate * limit_ms.clamp(0., 10.) / 1000.).round() as usize;
        let mut plan = Self {
            routes: routes.to_vec(),
            bpm: p.tempo[0].bpm.as_bpm(),
            ..Default::default()
        };
        let mut budget = 32_000_000usize;
        for (i, track) in routes.iter().enumerate() {
            let mut chain = vec![];
            let mut total = 0;
            for id in p.tracks.get(track).into_iter().flat_map(|t| &t.chain) {
                let d = &p.devices[id];
                let delay = insert_latency(d, rate);
                let memory = match d.kind.as_str() {
                    "delay" => 4 * p.sample_rate as usize + 2,
                    "reverb" => 5 * p.sample_rate as usize,
                    _ => delay,
                };
                if d.bypass
                    || d.sidechain.is_some()
                    || matches!(d.kind.as_str(), "drums" | "sampler" | "synth")
                    || delay > limit
                    || total + delay > 64
                    || memory > budget
                {
                    plan.bypassed
                        .push(format!("Route {} · {} ({id})", i + 1, d.kind));
                } else {
                    budget -= memory;
                    total += delay;
                    chain.push(d.clone());
                }
            }
            plan.delay = plan.delay.max(total);
            plan.chains.push(chain);
        }
        plan
    }
    fn prepare(self, rate: u32) -> Mix {
        Mix {
            chains: self
                .chains
                .iter()
                .map(|v| {
                    v.iter()
                        .map(|d| MonitorEffect::new(d, rate as f64, self.bpm))
                        .collect()
                })
                .collect(),
            clock: 0,
            slack: 64 - self.delay.min(64),
        }
    }
}
struct Mix {
    chains: Vec<Vec<MonitorEffect>>,
    clock: usize,
    slack: usize,
}
impl Mix {
    fn render(&mut self, input: &[f32]) -> [f32; 2] {
        let mut out = [0.; 2];
        for (i, &x) in input.iter().enumerate() {
            let mut v = [x; 2];
            if let Some(effects) = self.chains.get_mut(i) {
                for effect in effects {
                    v = effect.process(v, v, self.clock);
                }
            }
            out[0] += v[0];
            out[1] += v[1];
        }
        self.clock = self.clock.wrapping_add(1);
        out.map(|v| {
            if v.is_finite() {
                (v / input.len() as f32).clamp(-1., 1.) * 0.2
            } else {
                0.
            }
        })
    }
}
pub(super) struct Direct {
    samples: ArrayQueue<([f32; 32], usize)>,
    mode: u8,
    enabled: AtomicBool,
}
impl Direct {
    pub(super) fn new(rate: u32, mode: u8) -> Self {
        Self {
            samples: ArrayQueue::new(rate as usize / 10),
            mode,
            enabled: AtomicBool::new(mode == 2),
        }
    }
    pub(super) fn update(&self, playing: bool, recording: bool) {
        self.enabled.store(
            self.mode == 2 || self.mode == 1 && (!playing || recording),
            Release,
        );
    }
    pub(super) fn send(&self, frame: &[f32]) {
        if self.enabled.load(Acquire) {
            let mut block = [0.; 32];
            block[..frame.len()].copy_from_slice(frame);
            self.samples.force_push((block, frame.len()));
        }
    }
    fn output(&self, buf: &mut [f32], channels: usize, mix: &mut Mix) {
        let n = buf.len() / channels;
        let enabled = self.enabled.load(Acquire);
        let excess = self
            .samples
            .len()
            .saturating_sub(if enabled { n + mix.slack } else { 0 });
        for _ in 0..excess {
            self.samples.pop();
        }
        for dst in buf.chunks_mut(channels) {
            dst.fill(0.);
            if enabled && let Some((frame, len)) = self.samples.pop() {
                let [l, r] = mix.render(&frame[..len]);
                if dst.len() == 1 {
                    dst[0] = (l + r) * 0.5;
                } else {
                    dst[0] = l;
                    dst[1] = r;
                }
            }
        }
    }
}
fn default_output(rate: u32) -> Result<(cpal::Device, cpal::StreamConfig), String> {
    let output = cpal::default_host()
        .default_output_device()
        .ok_or("No default monitor output")?;
    let cfg = output
        .supported_output_configs()
        .map_err(|e| e.to_string())?
        .find_map(|f| {
            (f.sample_format() == Format::F32 && f.channels() > 0)
                .then(|| f.try_with_sample_rate(rate))
                .flatten()
        })
        .ok_or("Monitor needs float32 output at the project rate")?
        .config();
    Ok((output, cfg))
}

fn aligned_return(
    rate: u32,
    input_ns: u64,
    sweep_ns: u64,
    pcm: &[[f32; 2]],
) -> Result<i64, String> {
    if input_ns == 0 || sweep_ns < input_ns || sweep_ns - input_ns > 2_000_000_000 {
        return Err("No stable input clock".into());
    }
    let start = elapsed_frames(input_ns, sweep_ns, rate) as usize;
    latency(rate, pcm.get(start..).ok_or("No return after sweep")?)
}

/// Called only from the explicit cable test. No monitoring or take files.
/// Align the captured input to the output callback, so correlation includes
/// both driver delays but excludes stream startup and input warm-up.
pub fn calibrate(
    input: Input,
    channel: usize,
    device: &str,
    buffer: u64,
    events: bool,
) -> Result<(u64, i64), String> {
    let rate = input.rate();
    validate(rate, input.channels(), &[channel])?;
    let (output, mut cfg) = default_output(rate)?;
    let label = format!(
        "{} · {}",
        cpal::default_host().id().name(),
        output.description().map_err(|e| e.to_string())?
    );
    if device != label || !(1..=65536).contains(&buffer) {
        return Err("Select the shared system default output at the project rate first".into());
    }
    let status = Arc::new(Status::default());
    let ring = Arc::new(Ring::<1>::new(
        status.clone(),
        input.channels(),
        vec![channel],
        rate as usize * 4,
    ));
    let capture = open_input(&input, &ring)?;
    let start = Arc::new(AtomicU64::new(0));
    let build = |cfg: cpal::StreamConfig| {
        let channels = cfg.channels as usize;
        let signal = sweep(rate);
        let mut i = 0;
        let onset = start.clone();
        let fault = status.clone();
        let errors = status.clone();
        output.build_output_stream(
            cfg,
            move |dst: &mut [f32], _| {
                dst.fill(0.);
                if dst.len() != buffer as usize * channels {
                    fault.fail(DRIVER);
                    return;
                }
                if fault.fault.load(Acquire) != 0 {
                    return;
                }
                if i == 0 {
                    onset.store(clock_ns(), Release);
                }
                for f in dst.chunks_exact_mut(channels) {
                    let Some(sample) = signal.get(i) else { break };
                    f[0] = sample[0];
                    i += 1;
                }
            },
            move |_| errors.fail(DRIVER),
            None,
        )
    };
    cfg.buffer_size = cpal::BufferSize::Fixed(buffer as u32);
    // Use the same driver path as playback. Never save a CPAL measurement
    // against the shorter WASAPI write or vice versa.
    let playback = if events {
        None
    } else {
        Some(
            build(cfg)
                .or_else(|_| {
                    cfg.buffer_size = cpal::BufferSize::Default;
                    build(cfg)
                })
                .map_err(|e| e.to_string())?,
        )
    };
    capture.play().map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(4);
    let wait = |ready: &dyn Fn() -> bool| -> Result<(), String> {
        while !ready() {
            if let Some(reason) = status.issue() {
                return Err(format!("{reason}. Check output buffer size."));
            }
            if Instant::now() > deadline {
                return Err("Loopback timed out".into());
            }
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    };
    wait(&|| ring.frames.len() >= rate as usize / 4)?;
    if let Some(stream) = &playback {
        stream.play().map_err(|e| e.to_string())?;
        wait(&|| start.load(Acquire) != 0)?;
    } else {
        #[cfg(windows)]
        start.store(
            crate::live::cable_sweep(
                output.id().map_err(|e| e.to_string())?.id().into(),
                rate,
                buffer,
                &sweep(rate),
            )?,
            Release,
        );
        #[cfg(not(windows))]
        return Err("WASAPI calibration requires Windows".into());
    }
    let a = status.first_ns.load(Acquire);
    let b = start.load(Acquire);
    let need = elapsed_frames(a, b, rate).max(0) as usize + rate as usize + 2048;
    wait(&|| ring.frames.len() >= need)?;
    ring.seal();
    drop(playback);
    drop(capture);
    if let Some(reason) = status.issue() {
        return Err(reason.into());
    }
    let pcm = std::iter::from_fn(|| ring.frames.pop().map(|[v]| [v; 2])).collect::<Vec<_>>();
    Ok((
        status.period.load(Relaxed),
        aligned_return(rate, a, b, &pcm)?,
    ))
}
pub(super) fn open(rate: u32, status: Arc<Status>, plan: Plan) -> Result<cpal::Stream, String> {
    let (output, cfg) = default_output(rate)?;
    let channels = cfg.channels as usize;
    let errors = status.clone();
    let mut mix = plan.prepare(rate);
    let stream = output
        .build_output_stream(
            cfg,
            move |dst: &mut [f32], _| {
                status
                    .monitor
                    .as_ref()
                    .unwrap()
                    .output(dst, channels, &mut mix)
            },
            move |_| errors.fail(DRIVER),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

pub fn capacity(rate: u32, seconds: u32, channels: usize) -> Result<usize, String> {
    let n = (rate as usize)
        .saturating_mul(seconds as usize)
        .saturating_mul(channels);
    if n > 256 * 1024 * 1024 || seconds > 300 {
        return Err("Reduce buffered duration or armed inputs to stay within 1 GiB".into());
    }
    Ok(n)
}
pub(super) struct History {
    data: VecDeque<f32>,
    channels: usize,
    limit: usize,
}
impl History {
    pub(super) fn new(rate: u32, seconds: u32, channels: usize) -> Result<Self, String> {
        let limit = capacity(rate, seconds, channels)?;
        let mut data = VecDeque::new();
        data.try_reserve_exact(limit)
            .map_err(|_| "Unable to reserve capture memory")?;
        Ok(Self {
            data,
            channels,
            limit,
        })
    }
    pub(super) fn frames(&self) -> usize {
        self.data.len() / self.channels
    }
    pub(super) fn push(&mut self, frame: &[f32]) {
        if self.limit == 0 {
            return;
        }
        if self.data.len() == self.limit {
            self.data.drain(..self.channels);
        }
        self.data.extend(frame);
    }
    pub(super) fn iter(&mut self) -> impl Iterator<Item = &[f32]> {
        self.data.make_contiguous().chunks_exact(self.channels)
    }
}

/// A short, low-level exponential sweep with a soft attack and release.
pub fn sweep(rate: u32) -> Vec<[f32; 2]> {
    use alujo_dsp::math::wide::{exp, sin};
    let mut phase = 0.;
    (0..2048)
        .map(|i| {
            let p = i as f64 / 2048.;
            phase += std::f64::consts::TAU * 80. * exp(3.7 * p) / rate as f64;
            [(0.08 * sin(phase) * sin(std::f64::consts::PI * p)) as f32; 2]
        })
        .collect()
}
/// Correlate a recorded return with the reference at frame zero. A signed
/// correlation accepts inverted cables. Reject silence and unrelated material.
pub fn latency(rate: u32, response: &[[f32; 2]]) -> Result<i64, String> {
    let reference = sweep(rate);
    let energy = reference
        .iter()
        .map(|x| f64::from(x[0]).powi(2))
        .sum::<f64>();
    let mut best = (0., 0);
    for (i, block) in response
        .windows(reference.len())
        .take(rate as usize + 1)
        .enumerate()
    {
        let mut xy = 0.;
        let mut yy = 0.;
        for (a, b) in reference.iter().zip(block) {
            xy += f64::from(a[0]) * f64::from(b[0]);
            yy += f64::from(b[0]).powi(2);
        }
        if yy > 1e-8 {
            let score = xy.abs() / (energy * yy).sqrt();
            if score > best.0 {
                best = (score, i as i64);
            }
        }
    }
    if best.0 < 0.65 {
        Err("No clear loopback sweep in the first second".into())
    } else {
        Ok(best.1)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monitor_latency_budget_and_dry_input() {
        let mut p = Project::default();
        let mut track = alujo_studio::model::Track::default();
        for kind in ["utility", "limiter", "compressor"] {
            let mut d = Device {
                kind: kind.into(),
                ..Default::default()
            };
            if kind == "utility" {
                d.params.insert("polarity".into(), 1.);
            }
            if kind == "compressor" {
                d.params.insert("lookahead_ms".into(), 1.);
            }
            track.chain.push(kind.into());
            p.devices.insert(kind.into(), d);
        }
        p.tracks.insert("a".into(), track);
        let routes = vec!["a".into()];
        let plan = Plan::from_tracks(&p, &routes, 3.);
        assert_eq!(plan.delay, 48);
        assert_eq!(plan.bypassed.len(), 1);
        let dry = [0.5f32];
        let m = Direct::new(48000, 2);
        let mut mix = Plan::from_tracks(&p, &routes, 0.).prepare(48000);
        let mut out = [0.; 2];
        let allocations = allocation_counter::measure(|| {
            m.send(&dry);
            m.output(&mut out, 2, &mut mix);
        });
        assert_eq!(allocations.count_total, 0);
        assert_eq!(dry, [0.5]);
        assert!(out.iter().all(|v| *v < 0.));
        for _ in 0..256 {
            m.send(&dry);
        }
        m.output(&mut out, 2, &mut plan.prepare(48000));
        assert_eq!(m.samples.len(), 16);
    }
    #[test]
    fn duplex_calibration_excludes_stream_startup() {
        let mut x = vec![[0.; 2]; 12000 + 327];
        x.extend(sweep(48000).into_iter().map(|v| [-0.5 * v[0]; 2]));
        assert_eq!(aligned_return(48000, 1, 250000001, &x).unwrap(), 327);
        assert!(aligned_return(48000, 1, 0, &x).is_err());
        assert!(aligned_return(48000, 1, 3000000001, &x).is_err());
    }
    #[test]
    fn delay_and_dry_history() {
        let mut x = vec![[0.; 2]; 327];
        x.extend(sweep(48000).iter().map(|v| [-v[0] * 0.32; 2]));
        assert_eq!(latency(48000, &x), Ok(327));
        assert!(latency(48000, &[[0.; 2]; 2500]).is_err());
        let mut h = History::new(2, 2, 2).unwrap();
        for i in 0..10 {
            h.push(&[i as f32, -1.]);
        }
        assert_eq!(h.iter().map(|v| v[0]).collect::<Vec<_>>(), [6., 7., 8., 9.]);
        assert!(capacity(192000, 300, 32).is_err());
        let m = Direct::new(48000, 1);
        let mut out = [1.; 4];
        m.update(true, false);
        m.send(&[1.]);
        m.output(&mut out, 2, &mut Plan::default().prepare(48000));
        assert_eq!(out, [0.; 4]);
        m.update(false, false);
        m.send(&[1.]);
        m.output(&mut out, 2, &mut Plan::default().prepare(48000));
        assert_eq!(out, [0.2, 0.2, 0., 0.]);
    }
}
