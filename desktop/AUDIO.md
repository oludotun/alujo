# Desktop audio

Press **Play** to start the current project. **Stop** rewinds. **Loop** repeats the selected region or project. Use the transport click and count-in to mark the beat. The Audio panel in the status bar shows driver choice, estimated latency, diagnostics and device load. Changing the output affects this application only.

## Devices

The default uses CPAL with WASAPI, CoreAudio or ALSA. The Linux build supports optional `--features pipewire,jack` with their development packages. Windows builds can enable `--features asio` with the ASIO SDK. Availability of these optional backends has not been confirmed on the development laptop.

Windows users can explicitly choose an output labelled **WASAPI exclusive**. This reserves that output during playback or preview and can interrupt other apps. **Stop** releases it. Exclusive access is never automatic. If the device is busy or disallows exclusive access, choose System default. The driver may align the requested period to a larger size.

## Playback and meters

The Phase 1 graph produces 64-frame DSP blocks. The feeder sends 128 frames at a time to a preallocated queue of 24 packets. Playback starts once three quarters of the target queue are ready or the stream ends. At 48 kHz the 50-track queue holds up to 64 ms and primes 48 ms before starting. Sessions of up to 16 tracks target 12 packets with the normal 480-frame driver period. A delayed render packet can use this headroom without starving the driver. The callback transfers as many frames as the device actually requests, retaining partial packets across callbacks.

Locating and looping use four-bar warm-up and note chasing like the quick renderer. The next loop is prepared in parallel. A project revision rebuilds the plan at the current position. Large edits or distant seeks can interrupt playback during this preparation. Transient gain and pan changes expire after two seconds without refresh and are discarded by the next revision. At other device sample rates the monitor path uses linear interpolation. Export always uses the native project rate.

Peak and RMS meters show the latest rendered interval before output volume. The master and selected track use Phase 1 analysis on half-second windows, so LUFS describes that window. These measurements do not represent whole-song integrated loudness. Track and device times measure elapsed processing, which can include scheduling delays. The named device in a dropout record is the largest measured load in the last interval, not a proven cause. Driver stalls and stream errors trigger re-opening attempts. A physical unplug test is still required.

## Reproduce the checks

Run from the repository root.

```sh
cargo test --manifest-path desktop/Cargo.toml --locked --release --lib live
cargo run --manifest-path desktop/Cargo.toml --locked --release --example soak -- --outputs
cargo run --manifest-path desktop/Cargo.toml --locked --release --example soak -- 1800 --scroll
cargo run --manifest-path desktop/Cargo.toml --locked --release --example soak -- 28800
```

The first probe only enumerates formats. On Windows it also queries minimum and aligned exclusive periods without opening exclusive playback. The timed runs use application gain zero and never change system volume or driver settings. The 50 continuously sounding tracks, each with EQ and compressor, come from the same fixture as the Phase 1 throughput test. With `--scroll`, an offscreen 1280 × 800 view scrolls 2,000 clips and 10,000 notes using the desktop GPU draw code. It exercises rendering separately from the full interactive app. UI p99 includes GPU completion and excludes pacing sleeps. For the 30-minute product gate, repeat with the full desktop app. Generate the project in a new folder with `soak --fixture folder`.

Progress records appear every ten seconds. The counters distinguish empty queues, callbacks exceeding their deadline and driver interruptions. Peak render time covers 128-frame packets and can exceed 2.67 ms even with zero empty queues. Allocation counters cover application-owned sample transfer on the callback thread and DSP pulls separately. A source test rejects direct standard lock and wait operations in the transfer routines. It is not a runtime detector of locks inside dependencies. Driver internals and control threads are outside that guard. These counters cannot detect physical audio defects.

Exit 0 requires zero dropouts, zero callback allocations, 48 kHz and a 128-frame driver period. Exit 2 indicates a different observed device period. Any other failure needs investigation. An eight-hour run can establish allocation behaviour at its actual negotiated period but cannot establish the 128-frame gate if the device chose another size.

## Windows background checks

Use `./desktop/monitor-audio.ps1` for the eight-hour application-muted run. Optional `-AfterProcessId 1234` waits for the named process to finish. `-Seconds 1800 -Scroll` requests a thirty-minute offscreen scrolling workload. The script builds a release fixture, copies it to a fresh timestamped directory in `desktop/target/soaks` and returns the folder and monitor process ID. The directory contains `process-id.txt`, ten-second records in `progress.jsonl`, `diagnostics.log` and the final `exit-code.txt`. Stop the process ID in the file if needed. If still waiting for an earlier job, stop the monitor process instead. A cancelled run has no passing result. The script does not alter sleep settings or schedule a restart.

### Development observations on 30 December 2026

The ZBook reports only 480-frame shared formats at 48 kHz on its Realtek and FIFINE outputs. A read-only WASAPI query found minimum exclusive periods of 144 frames on both, with aligned requests near 128 of 144 and 160 respectively. Exclusive streams were not opened. Actual shared-mode callback sizes varied from 480 to 1,056. The 128-frame driver gate remains unverified.

The first scrolling run recorded three empty-queue events between 444.8 and 445.0 seconds during parallel builds. The peak 128-frame render time reached 23.26 ms by then. The fixture has no file-backed instruments and no disk reads during graph pulls. That initial run recorded another five queue underruns at 696–700 seconds, while the second test applied CPU contention. The slowest packet in the initial run reached 40.224 ms by that point. The counters do not establish a specific external cause. The feeder now requests above-normal scheduling on Windows, defers diagnostics briefly when the queue is low and starts playback with 75% of the target buffer. New preview loads and instrument auditions run on a decoder thread outside the feeder.

A separate 30.01-second trial added `--scroll --contend` while the first scrolling run continued. Sixteen CPU workers ran bursts of 250 ms every second. The Intel UHD 770 Vulkan offscreen view recorded p99 of 18.985 ms, above the 8 ms budget under this load. The revised feeder transferred 1,440,480 frames through 3,004 callbacks with zero observed application callback allocations, DSP pull allocations, driver errors, callback deadline misses or queue underruns. Five generated packets took longer than 2.67 ms. The worst render was 4.976 ms and the worst callback was 72 µs. Exit code 2 reflected the device period. This short trial does not supersede the failed long run.

The initial scrolling run finished after 1,800.02 seconds. Across 180,000 callbacks it recorded eight queue underruns, zero callback allocations, zero driver errors and zero missed callback deadlines. The worst render packet took 40.224 ms. The offscreen view reported 3.817 ms p99 across 108,053 frames. A later run of the revised feeder with the previous 32 ms diagnostic interval was stopped after 220 seconds, with no dropouts or application callback or DSP allocations at the last sample. The final build targets 60 reports per second when the queue has headroom. Start the full check with `./desktop/monitor-audio.ps1 -ScrollFirst30`. Keep its results separate from the earlier runs.
