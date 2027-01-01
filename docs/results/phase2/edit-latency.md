# Shared playback edit latency

31 December 2026 · HP ZBook Fury 16 G9 · [Individual measurements](edit-latency.csv) · [Playback dropout investigation](../../../desktop/AUDIO.md#shared-playback-investigation-on-the-zbook-31-december-2026)

## Results

The test ran on disposable copies of 8-track and 50-track songs with the application gain at zero. Each set cycles through gain, mute and adding notes. The Windows Realtek endpoint used shared WASAPI at 48 kHz. The final release build with `rt-audit` requested 128 frames and observed 480. The desktop preview is a separate optimized build with ASIO support and without instrumentation.

| Build and interval | Below 50 ms | Median | 95th percentile | Slowest |
|---|---:|---:|---:|---:|
| Phase 3 checkpoint a003676, idle 3 s | 0/6 | 105.955 ms | 110.320 ms | 110.320 ms |
| Intermediate serial flush, idle 3 s | 7/12 | 43.964 ms | 82.518 ms | 82.518 ms |
| Intermediate serial flush, regular | 47/48 | 33.345 ms | 43.860 ms | 50.136 ms |
| Final, regular | 48/48 | 34.114 ms | 39.217 ms | 39.670 ms |
| Final, idle 3 s | 12/12 | 33.045 ms | 42.467 ms | 42.467 ms |
| Final, idle 5.2 s | 6/6 | 31.261 ms | 37.837 ms | 37.837 ms |

The earlier shared comparison reported a **52.43 ms median**, 57.30 ms p95 and 90.97 ms maximum. Those figures are estimates. No loudspeaker or microphone was measured.

**All 66 final estimates were strictly below 50 ms.** The worst 8-track estimate was 36.100 ms and the worst 50-track estimate was 42.467 ms. At idle there were 56–64 ms of queued samples before each edit. The final runs recorded zero missing frames, dropouts, resets, driver errors, missed deadlines, exact pre-gain silent frames and measured callback or DSP allocations. Three packets exceeded their render time budget in the idle trials without starving the output. A concurrent optimized build ran during the three-second idle trial. System load varied and the runs did not reproduce identical disk delays.

## What changed

The original feeder could have 3,072 frames (64 ms) queued before a sudden edit. The new path keeps this reserve after idle. A bounded history of DSP and metronome state lets the feeder regenerate unread audio at the correct timeline position. The callback retains its current packet, checks replacement tickets and can read the original audio if a replacement is late. On compatible Windows stereo float32 devices, the shared writer limits queued device audio to one period plus 25% slack using the existing mix rate and period. Cable calibration uses the same output path with a distinct profile.

The intermediate serial runs included a 54.27 ms delay before submission during a concurrent release build. The engine now sends an eligible validated desktop edit to playback after writing the complete journal record, overlapping the storage flush. Replicas and the caller still wait for durable commit. An I/O failure can allow a brief preview before the engine restores the last committed project. See [IPC](../../../desktop/IPC.md).

## How to reproduce

Run from the repository root in PowerShell with paths to two local test projects. Use the shared system default. The script verifies zero application gain before starting playback. It checks for the sustained reserve before each idle edit, without pointer movement or an advance warning to the feeder.

```powershell
$env:CARGO_TARGET_DIR = "$PWD\target\edit-audit"
cargo build --locked --release --manifest-path desktop/Cargo.toml --features rt-audit --bin alujo-desktop
$exe = "$env:CARGO_TARGET_DIR\release\alujo-desktop.exe"
python tools/check_live_edits.py $exe $eight $fifty --edits 12 --repeat 2 --summary regular.json
python tools/check_live_edits.py $exe $eight $fifty --edits 6 --idle 3 --summary idle.json
python tools/check_live_edits.py $exe $eight $fifty --edits 3 --idle 5.2 --summary longer.json
```

Timing starts at server receipt. It includes validation, submission, rendering, callback position, graph delay and estimated endpoint delay using the device clock and reported stream latency. The CSV's journal figure is the round-trip acknowledgement time. It overlaps the output path and must not be added again. The measurement ends at the estimated output of the first packet for that revision. It excludes UI input handling, acoustic latency and the scheduled onset of a note.

The results apply to these projects and this machine. Resampling, changes to the timeline, active crossfades, device previews, count-ins, a loop boundary or state exceeding the 48 MiB per-graph history budget can leave queued audio to drain. The original exclusive 128, 256 and 512 frame tests failed. See the [stability retest](playback-stability.md) for the revised adapter. The eight-hour dropout repeat and simulated recording endurance test used their original binaries. Neither qualifies the new playback build.

For hands-on acceptance, follow the [producer and accessibility sessions](sessions.md) with the optimized build. Include a keyboard-only edit after at least five seconds of uninterrupted playback. Check for a click, a gap or a displaced beat. Physical loopback, listening, participant sessions and another long run on this revision remain open.
