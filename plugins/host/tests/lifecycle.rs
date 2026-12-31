//! Windows parent resources after repeatedly closing mixed 100-instance chains.
#![cfg(windows)]
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
use alujo_plugin_bridge::*;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{ProcessStatus::*, Threading::*};

fn resources() -> (u32, usize) {
    let mut handles = 0;
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    memory.cb = size_of_val(&memory) as u32;
    // SAFETY: process pseudo-handle is local. Both output buffers are valid
    // for the supplied lengths. The EX struct extends the base counters.
    unsafe {
        let p = GetCurrentProcess();
        assert_ne!(GetProcessHandleCount(p, &mut handles), 0);
        assert_ne!(
            K32GetProcessMemoryInfo(p, std::ptr::from_mut(&mut memory).cast(), memory.cb),
            0
        );
    }
    (handles, memory.PrivateUsage)
}

#[test]
#[ignore = "requires the pinned Windows CLAP and VST3 gain examples"]
fn repeated_hundred_instance_shutdown() {
    let exe = PathBuf::from(
        std::env::var_os("ALUJO_TEST_HOST")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_alujo-plugin-host").into()),
    );
    let plugins = ["ALUJO_TEST_CLAP", "ALUJO_TEST_VST3"].map(|key| {
        let path = PathBuf::from(std::env::var_os(key).unwrap())
            .canonicalize()
            .unwrap();
        let desc = Host::scan(&exe, &path).unwrap().remove(0);
        Plugin {
            path,
            id: desc.id,
            bus: 0,
            expected_latency: Some(0),
        }
    });
    let plan = Plan {
        rate: 48000,
        frames: 512,
        channels: 2,
        chain: plugins.into_iter().cycle().take(100).collect(),
    };
    let cycle = || {
        let mut host =
            Host::start(&exe, plan.clone(), Mode::Direct, Duration::from_secs(10)).unwrap();
        for n in 1..=32 {
            let input = [n as f32 / 64.; 1024];
            let mut output = [0.; 1024];
            let edits = [
                Parameter {
                    frame: 0,
                    id: 1,
                    stage: 0,
                    value: 0.5,
                },
                Parameter {
                    frame: 0,
                    id: 0,
                    stage: 99,
                    value: 0.25,
                },
            ];
            let events = if n == 1 { &edits[..] } else { &[] };
            assert_eq!(
                host.process(
                    &input,
                    events,
                    &mut output,
                    Instant::now() + Duration::from_secs(1)
                )
                .unwrap(),
                Status::Processed
            );
            assert_eq!(output, [input[0] / 8.; 1024]);
        }
        host.close().unwrap();
        std::thread::sleep(Duration::from_millis(40));
    };
    for _ in 0..4 {
        cycle();
    }
    let (baseline, initial) = resources();
    let mut peak = initial;
    for i in 1..=24 {
        cycle();
        let (handles, bytes) = resources();
        peak = peak.max(bytes);
        println!("cycle={i},handles={handles},private={bytes}");
        assert_eq!(handles, baseline);
    }
    println!("warm_handles={baseline},warm_private={initial},peak_private={peak}");
    assert!(
        peak <= initial + 1024 * 1024,
        "parent private bytes grew by >1 MiB"
    );
}
