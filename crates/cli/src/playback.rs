//! CPAL adapter for a prepared project. The optional recorder observes the
//! native samples before muting or device-format conversion.
// The device host measures callback deadlines. DSP never reads this clock.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
use alujo_studio::{Error, Result, engine, store::Store};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct Stats {
    done: AtomicBool,
    failed: AtomicBool,
    peak_us: AtomicUsize,
    callbacks: AtomicUsize,
    overruns: AtomicUsize,
    blocks: AtomicUsize,
    frames: AtomicUsize,
}
fn device_error(e: impl ToString) -> Error {
    Error::new("E_IO", "playback", e)
}

pub fn play(root: &Path, silent: bool, check: bool) -> Result<Value> {
    let store = Store::open(root, false)?;
    store.check_current_assets()?;
    let project = store.project.clone();
    drop(store);
    let rate = project.sample_rate;
    let mut live = engine::Live::prepare(&project, root)?;
    let total = live.remaining();
    if check && total > 32_000_000 {
        return Err(Error::new(
            "E_RANGE",
            "check",
            "Capture is limited to 32 million frames. Use play without --check for longer projects.",
        ));
    }
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| device_error("No default audio output"))?;
    let default = device.default_output_config().map_err(device_error)?;
    if default.sample_format() != cpal::SampleFormat::F32 || default.channels() < 2 {
        return Err(device_error("Select a stereo float32 output device"));
    }
    let mut config = default.config();
    config.sample_rate = rate;
    let channels = config.channels as usize;
    let capture: Arc<[AtomicU32]> = (0..if check { total * 2 } else { 0 })
        .map(|_| AtomicU32::new(0))
        .collect();
    let record = capture.clone();
    let stats = Arc::new(Stats::default());
    let state = stats.clone();
    let errors = stats.clone();
    let mut cursor = 0;
    let mut prime = rate as usize / 4;
    let mut scratch = [[0.; 2]; 1024];
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                let start = Instant::now();
                out.fill(0.);
                if prime > 0 {
                    prime = prime.saturating_sub(out.len() / channels);
                    return;
                }
                if cursor == total {
                    state.done.store(true, Release);
                    return;
                }
                for chunk in out.chunks_mut(channels * scratch.len()) {
                    let valid = live.pull(&mut scratch[..chunk.len() / channels]);
                    if live.fault_frame().is_some() {
                        state.failed.store(true, Release);
                        return;
                    }
                    for (sample, dst) in scratch[..valid]
                        .iter()
                        .zip(chunk.chunks_exact_mut(channels))
                    {
                        if check {
                            record[2 * cursor].store(sample[0].to_bits(), Relaxed);
                            record[2 * cursor + 1].store(sample[1].to_bits(), Relaxed);
                        }
                        if !silent {
                            dst[..2].copy_from_slice(sample);
                        }
                        cursor += 1;
                    }
                }
                state.callbacks.fetch_add(1, Relaxed);
                state.frames.store(cursor, Relaxed);
                state.blocks.store(live.blocks_rendered(), Relaxed);
                let elapsed = start.elapsed();
                state
                    .peak_us
                    .fetch_max(elapsed.as_micros() as usize, Relaxed);
                if elapsed.as_secs_f64() * rate as f64 > (out.len() / channels) as f64 {
                    state.overruns.fetch_add(1, Relaxed);
                }
            },
            move |_| errors.failed.store(true, Release),
            None,
        )
        .map_err(|e| device_error(format!("Cannot open stereo output at {rate} Hz: {e}")))?;
    stream.play().map_err(device_error)?;
    let deadline = Instant::now() + Duration::from_secs(10 + total as u64 / u64::from(rate));
    while !stats.done.load(Acquire) {
        if stats.failed.load(Acquire) || Instant::now() > deadline {
            return Err(device_error("Stream stopped or timed out"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // Let the final device buffer drain before releasing the stream.
    std::thread::sleep(Duration::from_millis(100));
    drop(stream);
    if stats.failed.load(Acquire) || stats.frames.load(Relaxed) != total {
        return Err(device_error("Incomplete playback"));
    }
    let mut report = json!({"rate":rate,"frames":total,"silent":silent,"callbacks":stats.callbacks.load(Relaxed),
        "blocks":stats.blocks.load(Relaxed),"peak_us":stats.peak_us.load(Relaxed),"overruns":stats.overruns.load(Relaxed)});
    if check {
        let samples: Vec<_> = capture
            .chunks_exact(2)
            .map(|a| {
                [
                    f32::from_bits(a[0].load(Relaxed)),
                    f32::from_bits(a[1].load(Relaxed)),
                ]
            })
            .collect();
        let hash = alujo_kernel::pcm_hash(rate, &samples);
        let offline = engine::render(&project, root, false)?;
        if hash != alujo_kernel::pcm_hash(rate, &offline.master) {
            return Err(Error::new(
                "E_VERIFY",
                "playback",
                "Captured project PCM differs from offline render",
            ));
        }
        report["pcm_hash"] = hash.to_string().into();
        report["matches_offline"] = true.into();
    }
    Ok(report)
}
