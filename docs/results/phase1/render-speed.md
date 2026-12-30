# Fifty-track offline render performance

**Engine 0.2 update.** The figures below describe 0.1. The 0.2 engine
reuses pools between renders and interpolates coefficients over control
intervals of up to 16 frames. This changes the moving EQ sweep digest to
`0e9cac18d8638eae7817e51067f6b14cb6b11758b2fac5cb8bbe4b907240e2e9`.
The static hash is unchanged. Both digests matched in a Windows release
run at 1, 2, 8, 24 and automatic worker counts. The single automatic run
measured 23.54× static and 19.73× automated during concurrent builds.
These individual measurements do not replace the five-run medians.


Run `cargo run --release -p alujo-studio --example fifty_tracks -- 0 5`. The first argument selects the worker count. Zero uses the engine default. The second selects the number of repetitions. The benchmark prints all timings in ascending order, the median speed as a multiple of real time and the PCM digest. To reproduce the baseline, copy the same example into a checkout of `32495b9` and run the same command.

## Workload and timing

The example renders eight seconds at 48 kHz. All 50 tracks play continuously. Each track holds a separate note on the keys synth and runs through an eight-band EQ with one active band at 1 kHz, then a compressor with a −24 dB threshold. The static case boosts that band by 3 dB. The automated case changes the same gain on every track from +3 to −3 to +3 dB over the render. All projects use the same note range, velocities, gain and pan positions.

The timer covers `Graph::finish` including creation of its worker pool, synthesis, effects and summing into the stereo master. It excludes project construction, graph compilation, hashing, analysis and disk export. Each run uses a fresh graph. No run is discarded. The two workloads have separate pinned PCM hashes captured with the original renderer.

## Development machine measurements

These Windows measurements use the HP ZBook with an i9-12950HX, 16 cores, 24 logical processors and 64 GB RAM. Other development work was running on the machine. Timings can vary with load and power management.

| Version | EQ gain | Workers | Five renders in seconds | Median speed |
| --- | --- | ---: | --- | ---: |
| Baseline | Static | 8 (default) | 0.6500, 0.6522, 0.6797, 0.6979, 0.7175 | 11.77× |
| Baseline | Automated | 8 (default) | 10.1401, 10.2769, 10.7496, 10.9212, 11.2931 | 0.74× |
| Updated | Static | 24 (default) | 0.3264, 0.3288, 0.3488, 0.3737, 0.4087 | **22.94×** |
| Updated | Automated | 24 (default) | 0.5144, 0.5188, 0.5252, 0.5735, 0.6248 | **15.23×** |
| Updated | Static | 8 | 0.5664, 0.5762, 0.5825, 0.5949, 0.6048 | 13.73× |
| Updated | Automated | 8 | 0.6713, 0.6978, 0.7791, 0.8185, 0.8277 | 10.27× |

Four of the five updated static renders cleared 20× on the default worker setting. The slowest took 0.4087 s against a 0.4000 s budget. The automated workload took 1.51 times the static median after the changes and 15.82 times before. The fixed eight-worker measurements show how much of the static speedup depends on the larger worker pool.

All renders reproduced their respective baseline PCM hashes.

| EQ gain | BLAKE3 PCM digest |
| --- | --- |
| Static | `2412e392acf7c2d8707cd39a4c492e42d0ee220757bbc95033d32784559b0be5` |
| Automated | `bfcb0632b2be9ded1db8d7086c08d4adeeae08c27788050157a1e61846ca9068` |

This is a local offline fixture. The 8-core, 16 GB reference laptop remains untested. These timings cannot establish live device deadlines or 30-minute dropout performance.

## Implementation and checks

- EQ automation resolves parameter names when the graph is compiled. Changing a band updates its own coefficients. Zero-gain bands are skipped. Automation still evaluates the original curve at every sample.
- The compressor caches its slope and constants. Levels safely below the knee have a unity gain target. The original log-domain calculation still runs at and above the knee.
- A single centered synth voice computes one channel and duplicates it before panning. A spread unison voice keeps independent stereo processing.
- Buses sum contiguous blocks in the original track order with 64-bit accumulation. Offline parallel work now starts at 8,192 frames when two or more nodes can run simultaneously. The default worker count is bounded by available parallelism, graph width and 24 workers.

Each of the eight bands accepts `bandN_type` with 0 for a bell (the default), 1 for a low shelf and 2 for a high shelf. The frequency control marks the half-gain point in dB. For example, set `band1_type` to 1, `band1_hz` to 120 and `band1_db` to 6 for a low shelf that adds 3 dB at 120 Hz.

Run `cargo test -p alujo-studio engine::fx::tests -- --nocapture` to check the compressor knee, per-sample EQ updates and shelf impulse responses. The shelf tests compare DC, the selected frequency and Nyquist at 120 Hz, 1 kHz and 18 kHz with −12 dB and +6 dB settings. The maximum measured error was 0.00000068 dB.
