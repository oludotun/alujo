# Phase 0 evidence

30 December 2026 · [specification](../../spec/phase-00.md) · [reproduction commands](../../../README.md) · [Windows lab](../../../lab/README.md)

**Keep Phase 1 on hold.** The native fixture passed the clean-build comparison. The plugin isolation test passed under the stated capture conditions. The owner kept the reference laptop model open, so the UI measurements below are preliminary. The Nigerian registry check and human input assessments remain open.

## Native audio

The [first matrix](https://github.com/oludotun/alujo/actions/runs/52715394299) and the [full comparison](https://github.com/oludotun/alujo/actions/runs/52715394600) passed on commit `24dbd63`. Each build rendered the same [60-second score](../../../tests/golden/phase0/score.rs) 96 times. The runner list was Windows x64, Linux x64, Linux ARM64 and macOS ARM64. The workers were 1, 2, 8 and 24. Scalar and native SIMD each ran with callback sizes 64, 128, 441 and 1,024.

| Sample rate | Matching renders over the four builds on four platforms | BLAKE3 PCM digest |
| --- | ---: | --- |
| 44,100 Hz | 512 | `eda8866c45fe2b34fdca275bb19e4b3fcd9eb0e51a76b5fc36e7ce61f6c919fa` |
| 48,000 Hz | 512 | `cf5806e1d6862adbbe388791013f8272e7ec3bf03daba914d6db3152e4d797e9` |
| 96,000 Hz | 512 | `e1e70c8ee1cdf7107bd785b13f5b2e98e0310dda9d1b198c0529b7509557ca0a` |

Three clean builds used Rust 1.95.0. The fourth used 1.96.0 and gave identical results. All 16 downloaded reports were byte-identical. One [matrix](matrix.txt) is retained with SHA-256 `5173ed41bda28c47683d1ea4639a005bf5b063f07219276a3b0e227dd5da4ace`. [The comparison script](../../../tools/compare_matrix.py) requires every configuration exactly once and checks each rate against the reference.

The rate sweep exercises the complete fixture. SIMD is used for the effect send and stereo return, while oscillator phases and recursive state remain scalar f64. The scheduler runs independent source tasks over the whole timeline and reduces buses in ID order. A pre-rendered FIFO simulation and a device callback consuming memory cannot demonstrate real-time synthesis capacity.

## Task ledger

| Task | Outcome and scope |
| --- | --- |
| P0-01–02 | Checked a fresh public clone, sign-off, core dependency policy, four hosted targets and shared artifacts. |
| P0-03 | The intentional fixture produced all 20 expected rejected lines. Clippy covers listed methods and types, with stricter collection bans in the native path. |
| P0-04 | 904 f32 test vectors within one ULP. The exact output digest matched on all targets. The table samples the input domain. |
| P0-05 | One million finite input lanes compared against scalar. The ZBook ran SSE2 and AVX2, the two ARM64 runners exercised NEON. |
| P0-06 | Sampled tick round trips within one tick across ten hours with steps, rising and falling ramps. |
| P0-07 | Eight detuned lead voices, bass glide, six generated drum samples with interpolation, filter, envelope, kick detector, compressor and modulated eight-line delay network. Short signal tests check finite output, level, stereo and clipping. |
| P0-08 | 10,000 shuffled ready lists reduced to one digest. The schedule test uses a small order-sensitive graph. The full fixture independently varies real worker counts. |
| P0-09 | Two 44.1 kHz scalar and SIMD traces matched. Flipping a bit in a stored digest located block 3, node 29 and wrote a 95,929-byte replay dump with send samples and reverb state. |
| P0-10 | Passed for the fixture. The [D2 decision](../../decisions/0004-reproducibility.md) limits the public claim. |
| P0-11 | Full 48 kHz callback capture matched the offline fixture. |
| P0-12–13 | Both GPU experiments ran. Screen-reader speech, IME, trackpad and pen acceptance still need hands-on testing. |
| P0-14 | Both hosting experiments ran. See the timing and crash limits below. |
| P0-15 | Owner retained 8 cores, integrated graphics and 16 GB. Exact laptop deliberately open. Keep F10 proposed. |
| P0-16 | Owner retained Alujo and the personal repository. [Name checks](name.md) include the Nigeria exception. |
| P0-17 | Recorded [arithmetic](../../decisions/0001-native-arithmetic.md), [UI](../../decisions/0002-ui.md), [plugin host](../../decisions/0003-plugin-host.md) and [D2 scope](../../decisions/0004-reproducibility.md). UI and production plugin selection remain provisional. |

## Device and plugin results

Preliminary machine for all local measurements was an HP ZBook Fury 16 G9 with i9-12950HX and 64 GB. CPAL used the Windows default output at 48 kHz. The callback captured the native stereo bus before adding any plugin return and before silencing the output. No physical listening or loopback measurement was performed.

The first runs detected two to three startup timing discontinuities at frames 1,056–2,016. They also occurred without plugin kills. The revised player writes at least 250 ms of startup silence and reports startup independently. Each final run reported two silent startup gaps. During active playback all three reported zero CPAL errors and zero predicted playback gaps exceeding the preceding buffer duration by more than 2 ms. Smaller gaps could escape this detector.

| Test | Native frames captured | Callbacks | Processed plugin blocks | Outcome |
| --- | ---: | ---: | ---: | --- |
| Full capture | 2,880,000 | 6,000 | 0 | Same digest as 48 kHz above |
| Direct clack-host and vst3 | 335,520 | 699 | 500 | 100 confirmed kills, native prefix matched |
| plughost | 399,840 | 833 | 500 | 100 confirmed kills, native prefix matched |

[Callback observations](callback.txt) include the earlier gaps. Each crash test alternated 50 CLAP and 50 VST3 hosts with one gain instance, and killed the process after submitting the final returned block to the mixer. The native track plays throughout. This does not test a plugin crashing inside its own sample loop.

[Latency measurements](plugin-latency.csv) include both passes for 1, 10 and 50 gain instances, 64 and 128 frames, and both formats. Each cell uses 1,000 timed trips after 50 warmups. The final p99 ranges were 46.0–200.6 µs for the direct path and 98.8–293.6 µs for plughost. One direct CLAP round trip took 1,523.6 µs, exceeding the 1,333.3 µs period of 64 frames at 48 kHz. The timing tests ran alongside other development activity. Treat the distributions as exploratory, especially the tails.

## GPU and input results

Each offscreen run used a 1280 × 800 Vulkan texture at 100% scale. After 12 warmup frames the script paced 100 meters, 2,000 clips on 100 tracks, waveforms, 10,000 notes, horizontal scroll, zoom and a changing selection box at 60 Hz. The measured duration includes rendering and a GPU completion fence. It excludes pacing sleep and display presentation. A slow frame advances the script past missed ticks. The [measurements](gpu.csv) include frame counts and maxima.

| Renderer | Intel UHD p99 | RTX A5500 Laptop p99 |
| --- | ---: | ---: |
| egui painter | 13.679 ms | 37.112 ms |
| Slint with FemtoVG | 133.145 ms | 119.621 ms |
| egui with instanced wgpu grid | 4.131 ms standalone, 6.752 ms during concurrent work | No full run |

The standalone hybrid run measured 17,999 frames in 300 seconds, with 1.845 ms median and 28.121 ms maximum. The 99th percentile was below 8 ms on the ZBook. This result does not close the reference hardware gate.

Both initial renderers missed the proposed target. The hybrid draws waveform coverage in a shader and uses egui for meters, titles and selection. The first integrated hybrid test ran alongside the discrete egui test. Other development tasks and native window checks overlapped some baselines. Do not infer relative GPU speed from these timings.

We inspected rendered title and waveform samples at 100%, 150% and 200%. The text scaled in all three paths. Slint centred the waveform inside the clip, with more blank space at either side than the egui paths. Slint's repeated-item piano roll needed fewer lines. Direct wgpu required an additional shader and pipeline. Both native inspectors opened on Windows, but automated inspection did not establish spoken track, clip or note values. No complete weighted score is available.

## Repeat the checks

Run `python tools/check_phase0.py` from the repository root to check the archived reports. Run `cargo test --workspace --locked` for core tests and follow the [lab instructions](../../../lab/README.md) for fresh measurements. The [Windows lab workflow](https://github.com/oludotun/alujo/actions/runs/52718334753) checks compilation, lint, tests and dependency licences. It does not perform the device tests. Cargo-deny reported duplicate transitive versions in the separate lab workspace.

For the full audio comparison use the **Phase 0** workflow's **Run workflow** action. Download all four artifact directories and run `python tools/compare_matrix.py <download-directory> workflow_dispatch`. Missing settings, cross-platform mismatches or drift from the pinned fixture on Rust 1.95 cause a failure.
