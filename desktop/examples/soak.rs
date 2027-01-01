//! Exercise the actual CPAL stream, with speaker gain forced to zero.
//! Reject underruns, device restarts, callback allocations and missed deadlines.
//! The driver can negotiate a different period; never claim 128 if it did.
use alujo_desktop::live::Live;
use alujo_studio::store::Store;
use serde_json::json;
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
#[path = "../../crates/studio/examples/support/fifty.rs"]
mod fifty;
#[path = "support/scroll.rs"]
mod scroll;
fn main() {
    let mut args = std::env::args().skip(1);
    let arg = args.next().unwrap_or_else(|| "30".into());
    if arg == "--outputs" {
        #[cfg(windows)]
        for info in alujo_desktop::live::exclusive_capabilities(48000) {
            println!("{info}")
        }
        use cpal::traits::{DeviceTrait, HostTrait};
        for host in cpal::available_hosts()
            .into_iter()
            .filter_map(|id| cpal::host_from_id(id).ok())
        {
            for device in host.output_devices().unwrap() {
                let name = device.description().unwrap().to_string();
                println!("{} {name}", host.id().name());
                for cfg in device
                    .supported_output_configs()
                    .unwrap()
                    .filter(|c| c.min_sample_rate() <= 48000 && c.max_sample_rate() >= 48000)
                {
                    println!(
                        "{}ch {:?} {:?}",
                        cfg.channels(),
                        cfg.sample_format(),
                        cfg.buffer_size()
                    )
                }
            }
        }
        return;
    }

    let p = Arc::new(fifty::fixture(false));
    if arg == "--fixture" {
        let name = args.next().expect("Choose a new project directory");
        Store::create(Path::new(&name), (*p).clone())
            .unwrap()
            .checkpoint()
            .unwrap();
        return;
    }
    let flags: Vec<_> = args.collect();
    let first_half_hour = flags.iter().any(|a| a == "--scroll-first-30");
    let mut scroll = flags
        .iter()
        .any(|a| a == "--scroll" || first_half_hour)
        .then(scroll::Scroll::new);
    let contention = flags.iter().any(|a| a == "--contend");
    let seconds = arg
        .parse::<u64>()
        .expect("Supply test duration in seconds")
        .max(1);
    if !cfg!(feature = "rt-audit") {
        eprintln!(
            "Build the timed playback test with --features rt-audit so allocation counts are measured."
        );
        std::process::exit(3);
    }
    let mut live = Live::new();
    live.update(p, Path::new("."));
    live.command(json!({"op":"volume","value":0.0}));
    live.command(json!({"op":"loop","enabled":true}));
    live.command(json!({"op":"play"}));
    let start = Instant::now();
    let jobs = if contention {
        std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(2).clamp(1, 16))
    } else {
        0
    };
    for worker in 0..jobs {
        std::thread::spawn(move || {
            let mut word = worker as u64 + 1;
            while start.elapsed().as_secs() < seconds {
                std::thread::sleep(Duration::from_millis(750));
                let phase = Instant::now();
                while phase.elapsed() < Duration::from_millis(250) {
                    for _ in 0..4096 {
                        word = word.wrapping_mul(31337).rotate_left(5)
                    }
                    std::hint::black_box(word);
                }
            }
        });
    }
    let mut last = 0;
    let mut peak = 0f64;
    let mut momentum = 0.;
    let mut peak_us = 0;
    let mut peak_cb = 0;
    let mut reads = 0;
    let mut min_buffer = u64::MAX;
    let mut max_buffer = 0;
    loop {
        if let Some(view) = &mut scroll
            && (!first_half_hour || last < 1800)
        {
            view.draw();
            let target = Duration::from_secs_f64(view.times.len() as f64 / 60.);
            std::thread::sleep(target.saturating_sub(start.elapsed()));
        } else {
            std::thread::sleep(Duration::from_millis(40));
        }
        let s = live.status();
        if let Some(e) = s["error"].as_str().filter(|v| !v.is_empty()) {
            panic!("Driver error: {e}")
        }
        let rate = s["rate"].as_u64().unwrap_or(48000);
        let frames = s["frames"].as_u64().unwrap_or(0);
        if start.elapsed().as_secs() > seconds + 12 {
            panic!("Driver stopped or missed duration: {frames} frames")
        }
        if frames == 0 {
            continue;
        }
        min_buffer = min_buffer.min(s["min_buffer"].as_u64().unwrap());
        max_buffer = max_buffer.max(s["max_buffer"].as_u64().unwrap());
        peak = peak.max(s["load"].as_f64().unwrap_or_default());
        peak_us = peak_us.max(s["peak_us"].as_u64().unwrap_or_default());
        peak_cb = peak_cb.max(s["callback_us"].as_u64().unwrap_or_default());
        reads += 1;
        momentum += s["load"].as_f64().unwrap_or_default();
        let done = frames >= seconds * rate;
        if done || frames / rate >= last + 10 {
            println!(
                "{}",
                json!({"tracks":50,"scroll_first_30":first_half_hour,"cpu_burst_workers":jobs,"feeder_priority":s["priority"],"render_overruns":s["render_overruns"],"ui_frames":scroll.as_ref().map(|s|s.times.len()),"ui_p99_us":scroll.as_ref().map(|s|s.p99()),"underruns":s["underruns"],"missed":s["missed"],"driver_errors":s["driver_errors"],"duration_s":frames as f64/rate as f64,"driver":s["device"],"rate":rate,"requested_frames":s["requested_frames"],
            "shared_event_output":s["shared_event_output"],"disk_dropouts":s["disk_dropouts"],
            "observed_buffers":[min_buffer,max_buffer],"callbacks":s["callbacks"],"frames":frames,"peak_load_pct":peak,"mean_load_pct":momentum/reads as f64,
            "gap_frames":s["gap_frames"],"recent_gaps":s["recent_gaps"],"queue_target":s["queue_target"],"queue_ms":s["queue_ms"],
            "urgent_refills":s["urgent_refills"],"urgent_packets":s["urgent_packets"],
            "peak_render_us":peak_us,"peak_callback_us":peak_cb,"dropouts":s["dropouts"],"incidents":s["incidents"],
            "dsp_allocations":s["dsp_allocations"],"callback_allocations":s["allocations"],"muted":s["volume"]==0.0,"final":done})
            );
            last = frames / rate;
        }
        if done {
            live.command(json!({"op":"stop"}));
            assert_eq!(s["volume"], 0.0);
            assert_eq!(s["allocations"], 0);
            assert_eq!(s["dsp_allocations"], 0);
            assert_eq!(s["dropouts"], 0);
            assert_eq!(s["gap_frames"], 0);
            assert_eq!(s["disk_dropouts"], 0);
            assert_eq!(rate, 48000);
            if min_buffer != 128 || max_buffer != 128 {
                eprintln!(
                    "The actual driver period differs from 128. This run is not the Phase 2 period gate."
                );
                std::process::exit(2);
            }
            break;
        }
    }
}
