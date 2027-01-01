# Desktop audio

Press **Play** to start the current project. **Stop** rewinds. **Loop** repeats the selected region or project. Use the transport click and count-in to mark the beat. The Audio panel in the status bar shows driver choice, estimated latency, diagnostics and device load. Changing the output affects this application only.

## Devices

On Windows with the default 128-frame request, Alujo tries event-driven shared WASAPI at the existing engine period for stereo float32 endpoints matching the project rate. It writes up to one period plus a quarter period of slack, counting frames already in the endpoint. The rest of the reserve stays editable. Other shared configurations use CPAL with WASAPI, CoreAudio or ALSA. The Linux build supports optional `--features pipewire,jack` with their development packages. Windows x64 packages include native ASIO support. The ZBook has no registered ASIO driver, so physical ASIO playback remains unverified.

On Windows, press **F12** while stopped. Leave **System default** selected to share the output, or choose **WASAPI exclusive** for a specific endpoint. To use an installed ASIO driver, press **Scan ASIO** and select the driver. This scan loads native drivers. Choose **Buffer** to request 128, 256, 512 or 1,024 frames. After pressing Play, compare the observed and requested sizes in the report. The driver can choose a different size. Output and buffer choices last for this session.

Exclusive and ASIO outputs can interrupt other apps during playback or preview. **Stop** releases the output. If the device is busy or disallows exclusive access, choose **System default**. Alujo never enables exclusive access automatically.

## Playback and meters

The project graph renders 64 frames per block. Independent tracks can run on persistent DSP workers. The feeder assembles 128-frame packets. The callback keeps partial packets between calls. The queue holds up to 24 packets.

- **Shared startup.** For periods of at least 8 ms, prime four rounded periods for the first 250 ms of delivered audio after a start or seek. Playback starts when this reserve is ready or the stream ends.
- **Interactive playback.** Target two rounded periods plus one packet, limited to 4–24 packets. With at least 25 ms of driver latency and no underrun since opening the stream, use one rounded period with a four-packet minimum. At 48 kHz with 480-frame callbacks, four packets give 10.67 ms.
- **Sustained playback.** After two seconds of audio without interaction, shared streams with callbacks of at least 8 ms raise the target. The Windows event-driven path uses all 24 packets (3,072 frames or 64 ms at 48 kHz). The CPAL path targets 40 ms plus the largest observed request, rounded up to packets and capped at 24. This is a target, not a guaranteed minimum. The callback drains packets while the feeder refills them. Device and graph delay add to this buffering.

Pointer motion in the app sends `prepare_edit` when the sustained reserve is active. That signal, selection, gestures, previews and project updates return to the interactive target. At matching rates, eligible mix and note edits restore the DSP state at the first available packet and replace unread audio. The callback keeps its current packet and can still read the original queue if rendering runs late. There is no need to move the pointer before editing. See the [muted edit timing results and limits](../docs/results/phase2/edit-latency.md).

During sustained shared playback, a full queue arms the refill check. If the deficit reaches two observed callback sizes or half the target, whichever is smaller, the feeder can use up to eight existing DSP threads including itself. It temporarily skips saving edit checkpoints until the queue recovers. The original PCM remains in order. An edit during recovery may have to wait for more queued audio to drain. `urgent_refills` counts these episodes and `urgent_packets` counts packets rendered in recovery. A new interaction or seek resets the check.

WASAPI exclusive polls endpoint padding and transfers one aligned period only when there is room. It requests at least two periods and rounds 18 ms up to whole periods. The software queue targets the same duration, rounded up to 128-frame packets and limited to 3–24 packets. At 48 kHz with a 144-frame period, the endpoint target is 864 frames and the software target is 896. Compatible edits can replace unread software packets. An empty endpoint during active playback counts as a missed deadline. The reported block size is the aligned transfer size. It cannot certify the hardware interrupt cadence.

For ASIO, the queue targets four device periods during the first 250 ms and after starvation. Otherwise it targets two periods plus 64 frames. Alujo rounds this total up once to whole packets and limits the target to 3–24 packets. With 144 or 160 frames at 48 kHz, the steady target is three packets (8 ms). This is the software queue alone.

The Windows feeder, DSP workers and exclusive output thread request MMCSS **Pro Audio** registration for their thread lifetimes and try above-normal scheduling if registration fails. The priority flag describes feeder registration only. Each output callback wakes the feeder directly. Diagnostics and analysis threads build JSON and replenish half-second buffers separately. A bounded pair of snapshots lets rendering skip a late report.

### What happens during an edit

- Play, seek and loop preparation use the same four-bar warm-up and note chase as quick rendering. Stop, explicit seeks and changes of sample rate or output invalidate queued samples. The next loop is prepared in parallel. Very short loops can still wait for preparation at the wrap.
- During playback, the compiler compares the new project with the active plan off the feeder thread. It coalesces superseded revisions. Gain, pan and mute commits can update the existing graph, including a prepared loop on its next pass. Temporary control gestures expire after two seconds or on commit.
- Score, automation, insert and routing edits build a replacement at the current sample position. The existing graph continues producing packets. At handover, the plans align to a common cursor, copy compatible voice and effects state, and mix over 10 ms at the device rate. The retiring plan is released on a separate thread. If preparation lags too far behind, the compiler retries while the existing plan keeps playing. New or incompatible devices cannot recover their earlier state through a transfer. Edits can take longer to become audible when loading large assets or rebuilding a large graph.
- The monitor converter retains both interpolation samples and its fractional position across packet boundaries. It uses linear interpolation only when the device rejects the project rate. This does not provide a band-limited downsampler. Export remains at the native project rate.

Peak and RMS meters show the latest rendered interval before output volume. Master and selected-track LUFS describe half-second windows. Use whole-song analysis for integrated loudness. Track and device times include scheduling delays. A device listed with an incident had a high measured load. Its presence alone cannot establish a cause. Driver stalls and stream errors trigger re-opening attempts. A physical unplug test is still required.

## Reproduce the checks

Run from the repository root.

```sh
cargo test -j 4 --manifest-path desktop/Cargo.toml --locked --release --lib live
cargo test -j 4 --manifest-path desktop/Cargo.toml --locked --release --features rt-audit --lib shared_output_tolerates_delayed_feeder -- --ignored --nocapture
cargo run -j 4 --manifest-path desktop/Cargo.toml --locked --release --example soak -- --outputs
cargo run -j 4 --manifest-path desktop/Cargo.toml --locked --release --features rt-audit --example edit_playback -- 12
cargo run -j 4 --manifest-path desktop/Cargo.toml --locked --release --features rt-audit --example soak -- 1800 --scroll
cargo run -j 4 --manifest-path desktop/Cargo.toml --locked --release --features rt-audit --example soak -- 28800
```

The ignored device test needs a shared 48 kHz output with a 480-frame period. It pauses the feeder on purpose while the app is muted. The `--outputs` probe only enumerates formats. On Windows it also queries minimum and aligned exclusive periods without opening exclusive playback. The timed runs use application gain zero and never change system volume or driver settings. The 50 continuously sounding tracks, each with EQ and compressor, come from the same fixture as the Phase 1 throughput test. With `--scroll`, an offscreen 1280 × 800 view scrolls 2,000 clips and 10,000 notes using the desktop GPU draw code. It exercises rendering separately from the full interactive app. UI p99 includes GPU completion and excludes pacing sleeps. For the 30-minute product gate, repeat with the full desktop app. Generate the project in a new folder with `soak --fixture folder`.

The edit test plays the 8-track subset and the full 50-track fixture at application gain zero. It applies a gain, mute or note edit every second. The per-edit clock starts at submission of the already committed project and measures plan handover and the first updated packet entering the callback. Where available, the estimated output time adds the driver timestamp delay and the packet offset within that callback. It does not measure UI or journal time, physical output, or the onset time of a scheduled note. The test fails on callback delays over 50 ms, queue resets, dropouts, missing samples, unexpected plan counts, an exact stereo zero run of at least 48 frames, or measured allocations. For a serial comparison set `ALUJO_AUDIT_WORKERS=1` for that process only. The override exists only in `rt-audit` builds.

Timed soak progress records appear every ten seconds. The counters distinguish empty queues, callbacks exceeding their deadline and driver interruptions. Peak render time covers 128-frame packets and can exceed 2.67 ms even with zero empty queues. The `rt-audit` feature enables the instrumented allocator. Library unit tests also use it. Normal packaged binaries exclude the shim and report unavailable allocation metrics as null. Callback counters cover application-owned sample transfer. DSP counters cover pulls on the feeder thread. They cannot observe allocations on other worker threads, in plan handovers, or outside the instrumented regions. A source test rejects direct standard lock and wait operations in the transfer routines. It is not a runtime detector of locks inside dependencies. Driver internals and control threads are outside that guard. These counters cannot detect physical audio defects.

Exit 0 requires zero dropouts, zero callback allocations, 48 kHz and a 128-frame driver period. Exit 2 indicates a different observed device period. Any other failure needs investigation. An eight-hour run can establish allocation behaviour at its actual negotiated period but cannot establish the 128-frame gate if the device chose another size.

## Windows background checks

Use `./desktop/monitor-audio.ps1` for the eight-hour application-muted run. Optional `-AfterProcessId 1234` waits for the named process to finish. `-Seconds 1800 -Scroll` requests a thirty-minute offscreen scrolling workload. The script builds a release fixture, copies it to a fresh timestamped directory in `desktop/target/soaks` and returns the folder and monitor process ID. The directory contains `process-id.txt`, ten-second records in `progress.jsonl`, `diagnostics.log` and the final `exit-code.txt`. Stop the process ID in the file if needed. If still waiting for an earlier job, stop the monitor process instead. A cancelled run has no passing result. The script does not alter sleep settings or schedule a restart.

### Compare idle and controlled CPU load

Build the instrumented soak example with `cargo build --manifest-path desktop/Cargo.toml --locked --release --features rt-audit --example soak`. On the Windows ASIO build machine use `python desktop/asio_build.py build --manifest-path desktop/Cargo.toml --locked --release --features asio,rt-audit --example soak`. Use a clean checkout and run the following command from the repository root in PowerShell 7.

```powershell
./desktop/monitor-playback-pair.ps1 -Executable ./desktop/target/release/examples/soak.exe
```

The monitor runs two consecutive 28,800-second shared trials using a single copied executable and checks its SHA-256 before each start. The first has no injected load. The second adds only `--contend`. Neither scrolls. The monitor requests that Windows stay awake during the pair and releases the request on exit. It leaves the display, volume and power plan alone. Keep the machine powered and the audio session signed in. Avoid extra builds during both trials.

The printed folder contains the checkout ID and executable digest in `plan.json`, and a separate `idle` and `load` directory with progress, diagnostics, exit code and system CPU samples. The checkout ID identifies the launch checkout. Always verify the supplied executable came from it. `result.json` records each final counter set and separates continuity from the 128-frame requirement. A completed failure still advances to the second condition. An interrupted trial stops the pair. Confirm the driver and observed sizes before comparing. See [measured runs](../docs/results/phase2/playback-stability.md).

### Queue an exclusive comparison after an eight-hour run

With the shared soak still running, supply its directory and the exact endpoint from `soak --outputs` without the WASAPI prefix. Use PowerShell 7 on Windows. This requires an awake, signed-in session. Other apps using that endpoint may prevent the test from starting.

```powershell
./desktop/monitor-exclusive.ps1 -AfterSoak $soakDirectory -Endpoint 'Speakers (Realtek(R) Audio)'
```

The worker snapshots the build and test projects, waits for the original process to exit and checks for a final record covering at least 28,800 seconds. A different negotiated period on that run does not block the comparison. It then requests 128 and 256 frames, adding 512 if neither passes. Each request covers 12 journalled edits on each of two projects (8 and 50 tracks), twice. The app verifies zero gain before playing. Read `result.json` for progress and `period-*.json` for observed periods, stream latency and per-project results.

The test estimates time from server receipt through the journal, rendering, callback offset, graph and driver delay. Exclusive mode adds the queued endpoint frames to the larger of one transfer period and the reported stream latency. This conservative estimate may include overlapping delay. A passing request requires all 48 estimates strictly below 50 ms, no lost edits or queue resets, zero dropouts and missing frames, and zero measured callback and DSP allocations. This excludes UI input, acoustic latency and the scheduled onset of individual notes. It cannot certify the separate 128-frame endurance requirement.

## Shared playback investigation on the ZBook, 31 December 2026

The eight-hour run `20261230-203059-298` finished with four queue underruns in two clusters at 15,575.3 and 26,723.2 seconds of delivered audio. There were no callback deadline misses, driver errors or measured DSP or callback allocations. Windows delivered 480–1,056 frames despite the 128-frame request. This run failed the dropout check.

| Cluster | Evidence in the original 10-second reports | Reproduction with the original queue |
|---|---|---|
| First | No new render overrun. The four-packet target held only 10.67 ms. | Three 480-frame reads with 96 frames left in the reader and no refill lost 832 frames across two calls. |
| Second | A new 37.963 ms peak packet time exceeded the expanded 24 ms reserve. | Four 480-frame reads with 96 frames left, nine packets queued and one refill lost 544 frames across two calls. |

These are plausible reproductions. The inferred deficits assume successive 480-frame requests between samples. The old reports lacked individual read sizes and wake times. A Windows snapshot event near the first cluster is only a timing correlation. The logs cannot identify the external cause or attribute a delay to any one instrument or effect. Driver latency is downstream of Alujo’s queue and cannot refill it.

The regression test now delivers continuous PCM for both sequences. The muted 50-track Realtek test also checks three 20 ms and three 38 ms feeder pauses. The soak records `gap_frames` and the last 12 short reads in `recent_gaps`, including callback index, requested and missing frames, monotonic time in microseconds, interval from the previous read, age of the last refill and elapsed time inside a render if one was active. A missing timestamp means no such timing was available. Reports are assembled outside the audio threads.

A 60-second muted scrolling run with 16 CPU workers in 250 ms bursts delivered 2,880,000 frames across 6,002 callbacks with zero missing frames, underruns, driver errors, deadline misses or measured DSP or callback allocations. Exit code 2 reflects the 480–1,056 frame periods. The concurrent offscreen UI measured 9.06 ms p99 under this load. This short test leaves the eight-hour repeat and 128-frame qualification open.

In a separate muted probe, the first gain change after three seconds without interaction reached estimated output in 98.24 ms (8 tracks) and 104.58 ms (50 tracks). Sending `prepare_edit` 100 ms before that change reduced the estimates to 50.44 and 50.20 ms respectively. These are single engine measurements. They exclude the advance notice and do not measure acoustic output or the complete UI path.

## Live edit checks on the ZBook, 30 December 2026

The shared Realtek output negotiated 48 kHz and requested 480–1,056 frames. Application gain stayed at zero. Each short run made 12 edits, one per second, in an eight-second loop. Eight commits patched the current mix and four added a note through plan replacement. Other development work and the earlier eight-hour check were running. These are preliminary measurements on this laptop.

| Tracks | Execution | Submission to callback, median / max | Estimated output, median / max | Median render load | Late packets | Slowest packet |
|---|---|---|---|---:|---:|---:|
| 8 | Default workers | 16.49 / 19.39 ms | 49.97 / 53.11 ms | 4.13% | 0 | 2.54 ms |
| 8 | Serial | 15.92 / 19.76 ms | 49.45 / 53.57 ms | 5.19% | 0 | 0.55 ms |
| 50 | Default workers | 13.32 / 18.32 ms | 46.48 / 51.48 ms | 14.96% | 2 | 3.20 ms |
| 50 | Serial | 16.65 / 17.79 ms | 48.98 / 50.95 ms | 32.38% | 5 | 3.27 ms |

All four runs delivered uninterrupted pre-gain PCM. Counters recorded zero missing frames, exact stereo zero runs, queue resets, callback deadline misses, driver errors and measured allocations. The 50-track default run took at most 0.192 ms for gain, 0.577 ms for mute and 1.734 ms for a new note to reach the renderer. The remainder includes waiting for already queued packets and driver output. All four largest estimates exceeded 50 ms on this earlier build. A silent run cannot establish physical output timing or subjective quality. Late generated packets remain visible even when the output queue absorbs them.

An earlier trial with a shorter startup threshold lost 288 frames on 50 tracks. Six prepared packets cover 768 frames, 288 short of the largest observed request. That trial recorded one underrun. The revised path primes the full startup target before enabling the callback. The successful short reruns above do not establish long-run stability.

### Shared reference for the exclusive comparison

The 0.2.2 instrumented engine ran the 48-edit test above in shared mode on the Realtek output, with the original shared soak still running. Observed callbacks covered 480–1,056 frames at 48 kHz. From server receipt to estimated output, 11 of 48 edits finished below 50 ms. The median was 52.43 ms, p95 was 57.30 ms and the maximum was 90.97 ms. No gaps, dropouts, render overruns or instrumented allocations were recorded. This timing includes the journal, which the earlier submission measurements excluded.

### Earlier feeder observations on 30 December 2026

These observations predate asynchronous plan swaps, parallel live DSP and the adaptive queue. The eight-hour run started at 19:36 uses its own copy of the earlier executable. Its results cannot qualify the revised path.

The ZBook reports only 480-frame shared formats at 48 kHz on its Realtek and FIFINE outputs. A read-only WASAPI query found minimum exclusive periods of 144 frames on both, with aligned requests near 128 of 144 and 160 respectively. Exclusive streams were not opened. Actual shared-mode callback sizes varied from 480 to 1,056. The 128-frame driver gate remains unverified.

The first scrolling run recorded three empty-queue events between 444.8 and 445.0 seconds during parallel builds. The peak 128-frame render time reached 23.26 ms by then. The fixture has no file-backed instruments and no disk reads during graph pulls. That initial run recorded another five queue underruns at 696–700 seconds, while the second test applied CPU contention. The slowest packet in the initial run reached 40.224 ms by that point. The counters do not establish a specific external cause. That version requested above-normal scheduling on Windows, deferred diagnostics briefly when the queue was low and started playback with 75% of the target buffer. New preview loads and instrument auditions run on a decoder thread outside the feeder.

A separate 30.01-second trial added `--scroll --contend` while the first scrolling run continued. Sixteen CPU workers ran bursts of 250 ms every second. The Intel UHD 770 Vulkan offscreen view recorded p99 of 18.985 ms, above the 8 ms budget under this load. The revised feeder transferred 1,440,480 frames through 3,004 callbacks with zero observed application callback allocations, DSP pull allocations, driver errors, callback deadline misses or queue underruns. Five generated packets took longer than 2.67 ms. The worst render was 4.976 ms and the worst callback was 72 µs. Exit code 2 reflected the device period. This short trial does not supersede the failed long run.

The initial scrolling run finished after 1,800.02 seconds. Across 180,000 callbacks it recorded eight queue underruns, zero callback allocations, zero driver errors and zero missed callback deadlines. The worst render packet took 40.224 ms. The offscreen view reported 3.817 ms p99 across 108,053 frames. A later run of the revised feeder with the previous 32 ms diagnostic interval was stopped after 220 seconds, with no dropouts or application callback or DSP allocations at the last sample. The build used for the 19:36 run targeted 60 reports per second when the queue had headroom. Start the full check with `./desktop/monitor-audio.ps1 -ScrollFirst30`. Keep its results separate from the earlier runs.
