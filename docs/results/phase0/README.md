# Phase 0 evidence

30 December 2026 · [specification](../../spec/phase-00.md) · [reproduction commands](../../../README.md) · [Windows lab](../../../lab/README.md)

**Phase 1 entry checks passed for the fixture.** The [headless engine checks](../../spec/phase-00.md#before-phase-1) cover parallel execution, SIMD performance, live synthesis and maths isolation. The [ZBook is the current test machine](zbook.md). The reference laptop comparison and pending [manual checks](../../../lab/ui-checks.md) are deferred until time and equipment permit. Phase 2 can proceed. The [subsequent mid-call plugin tests](../phase4/README.md) passed on Windows x64. Complete the [name review](name.md) before public launch.

## Native audio

The [original comparison](https://github.com/oludotun/alujo/actions/runs/52715394600) established the baseline. The [updated matrix](https://github.com/oludotun/alujo/actions/runs/52722915165) on `20eaae4` retained every hash. [Clean builds](https://github.com/oludotun/alujo/actions/runs/52722915529) confirmed the result on the new graph. Each build rendered the same [60-second score](../../../tests/golden/phase0/score.rs) 96 times. The runner list was Windows x64, Linux x64, Linux ARM64 and macOS ARM64. The workers were 1, 2, 8 and 24. Scalar and native SIMD each ran with callback sizes 64, 128, 441 and 1,024.

| Sample rate | Matching renders over the four builds on four platforms | BLAKE3 PCM digest |
| --- | ---: | --- |
| 44,100 Hz | 512 | `eda8866c45fe2b34fdca275bb19e4b3fcd9eb0e51a76b5fc36e7ce61f6c919fa` |
| 48,000 Hz | 512 | `cf5806e1d6862adbbe388791013f8272e7ec3bf03daba914d6db3152e4d797e9` |
| 96,000 Hz | 512 | `e1e70c8ee1cdf7107bd785b13f5b2e98e0310dda9d1b198c0529b7509557ca0a` |

Three clean builds used Rust 1.95.0. The fourth used 1.96.0 and gave identical results. All 16 downloaded reports were byte-identical. One [matrix](matrix.txt) is retained with SHA-256 `5173ed41bda28c47683d1ea4639a005bf5b063f07219276a3b0e227dd5da4ace`. [The comparison script](../../../tools/compare_matrix.py) requires every configuration exactly once and checks each rate against the reference.

### How the graph runs

The offline renderer keeps a pool for one render. Each voice advances in 64-frame blocks, with up to 64 blocks per worker handoff. Shuffling changes task order while each input keeps its node slot. The drum bus can mix alongside the filtered lead and sidechained bass. The previous window’s reverb and master overlap the next window’s sources and buses. Dependencies inside each recursive effect still advance serially. Only the final stereo PCM and optional trace grow with the song duration.

Live processing uses one 64-frame block on the device thread. Setup creates the event lists, one-shots, delay lines and scratch space. The callback runs the same instruments, mix and effects without waiting on a worker pool. Each pull carries at most 63 frames forward. Tests compare irregular pulls and all node traces across offline window boundaries.

### Release timing on the ZBook

The preliminary HP ZBook Fury 16 G9 has an i9-12950HX and 64 GB. The [render benchmark](../../../crates/cli/examples/render_speed.rs) rotated the order of eight configurations at 48 kHz with 441-frame pulls. These are median milliseconds for the full 60-second piece over five timed runs after one warmup. Each run includes setup and allocation. Hash checks are outside the timed interval. The same harness ran on [the prior graph](render-before.txt) from `2a88732` and [the updated graph](render-after.txt) from `20eaae4`, consecutively. Both files include minima and maxima.

| Workers | Prior scalar | Prior SIMD | Updated scalar | Updated SIMD |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 460.109 | 510.484 | 249.565 | 217.061 |
| 2 | 342.613 | 373.383 | 164.244 | 146.289 |
| 8 | 275.029 | 264.719 | 100.655 | 101.312 |
| 24 | 246.176 | 295.328 | 184.296 | 188.772 |

Eight workers gave the lowest medians. Eight-worker SIMD was 2.14× as fast as one-worker SIMD and 2.61× as fast as the previous eight-worker SIMD render. The 24-worker runs lost ground. At eight and 24 workers, scalar was marginally faster than SIMD with overlapping ranges. These results measure the whole change, including shorter buffers, silent sample skipping and batched delay-line reads. They do not establish the F10 budget for a 50-track project.

The [kernel benchmark](../../../crates/cli/examples/mix_speed.rs) measured the same 64 frames per call, checked identical output and took the median of nine 100,000-call runs after warmup. [Raw timings](mix-final.txt) are in nanoseconds per block. Both modes permit compiler vectorisation at the target baseline. AVX2 dispatch occurs once per kernel. The per-operation comparison uses the lane API for each tap vector on the same input layout.

| Backend | Send | Stereo return | Return with per-operation dispatch |
| --- | ---: | ---: | ---: |
| Scalar | 3.54 | 116.46 | 406.66 |
| SSE2 | 3.79 | 121.79 | 372.50 |
| AVX2 | 2.55 | 61.60 | 1,612.61 |

The AVX2 block return took 47% less time than scalar. Repeated AVX2 calls for isolated operations remain expensive. Recursive state, phases and bus sums stay in f64. These block measurements do not estimate the cost of an arbitrary eight-lane expression.

### Live capture and maths isolation

The [live capture](live-final.txt) generated 45,000 blocks on demand for 6,000 Windows CPAL callbacks of 480 frames each. The 2,880,000 frames matched the 48 kHz golden digest and a scalar render made after stopping the stream. Peak callback work took 2.954 ms of a 10 ms period. There were zero overruns, node faults, device errors and detected active playback gaps over the 2 ms tolerance. Two gaps occurred during silent preroll. Capture precedes monitor mute. Shorter gaps, analog output, 128-frame device deadlines and other hardware remain unverified.

In the original combined build, Cargo enabled the registry libm architecture feature. No resulting PCM change was observed. The [private package](../../../vendor/alujo-libm/README.md) has a separate identity and no selectable features. The [combined Windows test](https://github.com/oludotun/alujo/actions/runs/52722915184) checks the DSP dependency tree and compares 60 seconds of live 441-frame pulls against the saved 48 kHz hash with the UI and host built together.

## Task ledger

| Task | Outcome and scope |
| --- | --- |
| P0-01–02 | Checked a fresh public clone, sign-off, core dependency policy, four hosted targets and shared artifacts. |
| P0-03 | The intentional fixture produced all 20 expected rejected lines. Clippy covers listed methods and types, with stricter collection bans in the native path. |
| P0-04 | 904 f32 test vectors within one ULP. The exact output digest matched on all targets. The table samples the input domain. |
| P0-05 | One million finite input lanes compared against scalar. The ZBook ran SSE2 and AVX2, the two ARM64 runners exercised NEON. |
| P0-06 | Sampled tick round trips within one tick across ten hours with steps, rising and falling ramps. |
| P0-07 | Eight detuned lead voices, bass glide, six generated drum samples with interpolation, filter, envelope, kick detector, compressor and modulated eight-line delay network. Short signal tests check finite output, level, stereo and clipping. |
| P0-08 | 10,000 consecutive blocks with independently shuffled tasks matched the live serial graph bit for bit. A two-worker test checks that independent branches can overlap. |
| P0-09 | The updated 44.1 kHz SIMD trace matched the original scalar trace byte for byte. The one-bit change in a stored digest still located block 3, node 29 and produced a replay dump with send samples and reverb state. |
| P0-10 | Passed for the fixture. The [D2 decision](../../decisions/0004-reproducibility.md) limits the public claim. |
| P0-11 | The live 48 kHz callback generated the full fixture and matched offline PCM. |
| P0-12–13 | Both GPU experiments ran. Screen-reader speech, IME, trackpad and pen acceptance still need hands-on testing. |
| P0-14 | The native bus continued when the helper was killed after processing had returned on each backend. The [later mid-call check](../phase4/README.md) used live native playback. |
| P0-15 | Owner retained 8 cores, integrated graphics and 16 GB. Exact laptop deliberately open. Keep F10 proposed. |
| P0-16 | Owner retained Alujo and the personal repository. [Name checks](name.md) include the Nigeria exception. |
| P0-17 | Recorded [arithmetic](../../decisions/0001-native-arithmetic.md), [UI](../../decisions/0002-ui.md), [plugin host](../../decisions/0003-plugin-host.md) and [D2 scope](../../decisions/0004-reproducibility.md). UI and production plugin selection remain provisional. |

## Earlier device and plugin baseline

These earlier runs used pre-rendered PCM on the same ZBook. They establish the original timing and crash baseline. CPAL used the Windows default output at 48 kHz. The callback captured the native stereo bus before adding any plugin return and before silencing the output. No physical listening or loopback measurement was performed.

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

The standalone hybrid run measured 17,999 frames in 300 seconds, with 1.845 ms median and 28.121 ms maximum. The 99th percentile was below 8 ms on the ZBook. The [later ZBook measurements](zbook.md) retain the separate reference hardware comparison for when a suitable laptop is available.

Both initial renderers missed the proposed target. The hybrid draws waveform coverage in a shader and uses egui for meters, titles and selection. The first integrated hybrid test ran alongside the discrete egui test. Other development tasks and native window checks overlapped some baselines. Do not infer relative GPU speed from these timings.

We inspected rendered title and waveform samples at 100%, 150% and 200%. The text scaled in all three paths. Slint centred the waveform inside the clip, with more blank space at either side than the egui paths. Slint's repeated-item piano roll needed fewer lines. Direct wgpu required an additional shader and pipeline. Both native inspectors opened on Windows, but automated inspection did not establish spoken track, clip or note values. No complete weighted score is available.

## Repeat the checks

Run `python tools/check_phase0.py` from the repository root to check the archived reports. Run `cargo test --workspace --locked` for core tests and follow the [lab instructions](../../../lab/README.md) for fresh measurements. The [Windows lab workflow](https://github.com/oludotun/alujo/actions/runs/52722915184) checks compilation, lint, tests and dependency licences. It does not perform the device tests. Cargo-deny reported duplicate transitive versions in the separate lab workspace.

For the full audio comparison use the **Phase 0** workflow's **Run workflow** action. Download all four artifact directories and run `python tools/compare_matrix.py <download-directory> workflow_dispatch`. Missing settings, cross-platform mismatches or drift from the pinned fixture on Rust 1.95 cause a failure.
