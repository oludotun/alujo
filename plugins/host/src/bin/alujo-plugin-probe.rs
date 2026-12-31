//! Standalone worker-side smoke test. No audio device or song is opened.
// Control, worker and test deadlines are outside the deterministic graph.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
use alujo_plugin_bridge::{Host, Mode, Plan, Plugin, Status};
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !(2..=5).contains(&args.len()) {
        return Err(io::Error::other(
            "usage: alujo-plugin-probe TRUSTED.clap ID [frames [instances [blocks]]]",
        ));
    }
    let number = |i: usize, default: usize| -> io::Result<usize> {
        match args.get(i) {
            Some(s) => s
                .to_string_lossy()
                .parse()
                .map_err(|_| io::Error::other("expected a number")),
            None => Ok(default),
        }
    };
    let frames = number(2, 480)?;
    let count = number(3, 1)?;
    let blocks = number(4, 1000)?;
    if !(1..=100).contains(&count) || !(1..=100000).contains(&blocks) {
        return Err(io::Error::other(
            "expected 1-100 instances and 1-100000 blocks",
        ));
    }
    let plugin = Plugin {
        bus: 0,
        expected_latency: None,
        path: PathBuf::from(&args[0]).canonicalize()?,
        id: args[1]
            .to_str()
            .ok_or_else(|| io::Error::other("expected UTF-8 ID"))?
            .to_owned(),
    };
    let plan = Plan {
        rate: 48000,
        channels: 2,
        frames,
        chain: vec![plugin; count],
    };
    let exe = std::env::current_exe()?
        .with_file_name(format!("alujo-plugin-host{}", std::env::consts::EXE_SUFFIX));
    let mut worker = Host::start(&exe, plan, Mode::Direct, Duration::from_secs(10))?;
    let pid = worker.pid();
    let input: Vec<_> = (0..frames * 2)
        .map(|i| (i as f32 % 127. - 63.) / 256.)
        .collect();
    let mut output = vec![0.; input.len()];
    let mut timings = Vec::with_capacity(blocks);
    let mut changed = 0usize;
    let mut peak = 0.0_f32;
    for i in 0..blocks + 16 {
        let before = Instant::now();
        // Use a generous cutoff so slow blocks remain visible in the timing distribution.
        let status = worker.process(&input, &[], &mut output, before + Duration::from_secs(1))?;
        let elapsed = before.elapsed().as_nanos();
        if status != Status::Processed {
            return Err(io::Error::other(format!("plugin {status:?}")));
        }
        if i >= 16 {
            timings.push(elapsed);
            changed += usize::from(input != output);
            for sample in &output {
                peak = peak.max(sample.abs())
            }
        }
    }
    worker.close()?;
    timings.sort_unstable();
    let budget = frames as u128 * 1_000_000_000 / 48000;
    println!(
        "{}",
        serde_json::json!({"sample_rate":48000,"frames":frames,"instances":count,
        "blocks":blocks,"host_pid":pid,"changed_blocks":changed,"peak":peak,"budget_ns":budget,
        "over_budget":timings.iter().filter(|&&t|t>budget).count(),
        "median_ns":timings[blocks/2],"p99_ns":timings[blocks*99/100],"max_ns":timings[blocks-1]})
    );
    Ok(())
}
