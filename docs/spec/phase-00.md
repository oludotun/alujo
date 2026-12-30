# Phase 0: Prove the risky parts

**Outcome:** evidence on three questions (same audio everywhere, UI speed, plugin isolation), plus the project skeleton. Nothing here is a product.
**Features:** none.

[Implementation status, evidence and open checks](../results/phase0/README.md) are recorded separately so the original acceptance criteria remain visible.

## Design

### The test piece

`tests/golden/phase0/` holds a 60-second piece described in code, because the project format does not exist yet.

| Part | Content | What it tests |
|---|---|---|
| Tempo | 96 to 140 BPM linear ramp over bars 5–12 | `ln`, tick-to-frame rounding |
| Lead | Detuned saws, filter sweep, 8 voices | Oscillators, `tan`, `tanh`, voice stealing |
| Bass | Mono with glide | `exp2`, smoothing |
| Drums | Sampler, 6 one-shots, pitch changes | Interpolation |
| Buses | 2 groups, 1 return, sidechain from kick to bass | Summing order, delay compensation |
| Effects | Compressor, 8-line reverb with modulation | Recursion, subnormals, long state |
| Humanise | Random timing and velocity | Philox |

It is rendered at 44.1, 48 and 96 kHz, with 1, 2, 8 and 24 threads, in SIMD and scalar form, and with simulated device buffers of 64, 128, 441 and 1,024 frames. All runs at one sample rate must give one hash.

### Finding a mismatch

`alujo-hash-trace` writes a hash per node per block. Comparing two traces gives the first node and block that differ. With `--dump` it stores that node's inputs and state for a unit test. Build this before it is needed.

### UI experiment

The same screen in egui and Slint: 100 tracks, 2,000 clips, waveforms, 100 meters at 60 Hz, a piano roll with 10,000 notes, zoom, scroll and box selection. Scripted input drives both.

| Measure | Weight |
|---|---|
| 99th-percentile frame time, integrated and discrete GPU | 30% |
| Text and drawing quality at 100%, 150% and 200% scale | 15% |
| Screen reader reads track, clip and note | 20% |
| Effort to write the piano roll | 15% |
| Input: IME, trackpad, pen, multi-window | 20% |

### Plugin experiment

A separate process loads one CLAP and one VST3 plugin. Audio passes through shared memory with an event per direction. Try `plughost` and a `clack-host` plus `vst3` build. Measure round-trip time per block at 64 and 128 frames, with 1, 10 and 50 instances, then kill the process during playback.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P0-01 | Repository: workspace, licences, sign-off, `CODEOWNERS`, decision template, `cargo deny` | – | – | 0.2 | A clean clone builds with one command |
| P0-02 | CI on Windows x64, Linux x64, Linux ARM64, macOS ARM64 | – | P0-01 | 0.2 | All four run tests and share result files |
| P0-03 | Custom lints for F3 | – | P0-01 | 0.4 | A test file breaking each rule is rejected |
| P0-04 | `dsp::math` with accuracy tests against high-precision reference tables | – | P0-03 | 0.9 | Meet F3 accuracy and hashes with a private maths package isolated from UI features |
| P0-05 | `F32x8` with SSE2, AVX2, NEON and scalar versions | – | P0-03 | 0.6 | One million random lanes match bit for bit. Measure complete blocks against scalar |
| P0-06 | `time`: ticks, tempo map, conversion | – | P0-04 | 0.4 | Round trip within one tick over 10 hours, ramps included |
| P0-07 | Test devices: oscillator, filter, envelope, sampler, compressor, reverb | – | P0-04, P0-05 | 1.3 | Scalar and SIMD match; basic quality checks pass |
| P0-08 | Minimal graph and ordered multi-threaded scheduler | – | P0-05 | 0.8 | Independent branches overlap. 10,000 shuffled blocks match the serial graph |
| P0-09 | Hash and trace tool | – | P0-08 | 0.3 | Finds a deliberately planted one-bit error |
| P0-10 | Test piece and cross-platform comparison job | – | P0-02, P0-06, P0-07, P0-08, P0-09 | 0.4 | **First go/no-go:** one hash everywhere |
| P0-11 | Real-time player through `cpal` with a dropout counter | – | P0-08 | 0.4 | Callback synthesises on demand and the recorded native bus matches offline PCM |
| P0-12 | UI experiment, egui | – | P0-01 | 0.7 | Measurements recorded |
| P0-13 | UI experiment, Slint | – | P0-01 | 0.6 | Measurements recorded |
| P0-14 | Plugin experiment, both approaches | – | P0-11 | 0.8 | Record measurements. Verify mid-process termination before Phase 4 |
| P0-15 | Choose the reference machine; confirm or change F10 (person) | – | P0-10, P0-12 | 0 | ZBook for current tests. Confirm F10 when the reference laptop and time are available |
| P0-16 | Trademark searches (US, EU, UK, Nigeria), domain, organisation name (person) | – | – | 0 | Record searches and confirm the name before public launch |
| P0-17 | Decision records: maths, UI, plugin host, public promise for D2 | – | P0-10, P0-12, P0-13, P0-14 | 0 | Merged, and the plan updated |

Three groups can run side by side: P0-03 to P0-11 (audio), P0-12 and P0-13 (UI), and P0-14 once P0-11 exists.

## Gate procedure

### Before Phase 1

1. Exercise the bounded source, bus, sidechain, reverb and master stages. Check independent branch overlap, 10,000 shuffled blocks, partial pulls and node traces across window boundaries. Run the 96-setting comparison on all four targets from three clean builds. Each rate must match its saved hash.
2. Repeat with the next Rust release. A difference means the toolchain is part of the engine version. Report any change separately.
3. Benchmark the send and stereo return on identical data with the same reduction tree. Record end-to-end release times for 1, 2, 8 and 24 workers in both modes. Check the audio in every run. Report any slowdown. F10 applies to a different, 50-track workload.
4. Start the audio device with prepared events, samples and state only. Generate blocks on demand. Capture the native bus for 60 seconds before monitor mute, then compare with a scalar offline render. Require zero device errors, non-finite nodes, callback overruns and detected playback gaps over the 2 ms tolerance. Record startup gaps separately.
5. Build the host and UI together. Check that the DSP dependency resolves to the private featureless maths package and that a live pull test still gives the golden 48 kHz hash.

### Before Phase 2

Phase 2 can proceed on the HP ZBook Fury 16 G9. Use the [ZBook measurements](../results/phase0/zbook.md) as the current baseline. Run the UI script for five minutes on integrated graphics and compare p99 with 8 ms. Record discrete GPU results separately.

The owner deferred reference testing until a suitable laptop and time are available. Retain the 8-core, 16 GB integrated-graphics target and proposed F10 budgets. Repeat the workloads then and confirm or revise those budgets. Complete the [hands-on prototype checks](../../lab/ui-checks.md) as time and devices permit. Leave the weighted assessment incomplete until those observations exist. Neither deferred item blocks Phase 2 entry.

### Before Phase 4

Instrument a test plugin to signal entry into its process call and keep it in that call until terminated. Confirm the termination preceded the return. Alternate CLAP and VST3 for 100 confirmed kills per backend. Keep the native graph running and check its PCM, callback progress and dropout counters. Earlier terminations after a successful return only establish a baseline.

### Before public launch

Finish P0-16, including a recorded Nigerian registry result and review of similar marks. Recheck the [preliminary searches](../results/phase0/name.md) and record the final name decision.

## If something fails

| Failure | Response |
|---|---|
| Hash differs in one function | Replace that function; run again |
| Hash differs only with AVX2 | Ship SSE2/NEON only and measure the cost |
| Hash cannot be fixed at acceptable speed | Change D2 to "identical per platform" and rewrite the public promise |
| egui misses the frame budget, Slint does not | Switch to Slint, using its GPL option |
| Both miss | Draw the timeline and piano roll directly with wgpu inside either toolkit, then measure again |
| Plugin round trip is too slow at 64 frames | Process plugins at the device buffer size and group chains per host process |
