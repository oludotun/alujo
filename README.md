# Alujo

[![Phase 0 checks](https://github.com/oludotun/alujo/actions/workflows/ci.yml/badge.svg)](https://github.com/oludotun/alujo/actions/workflows/ci.yml)

Alujo is an open-source digital audio workstation in development. The goal is for musicians and software agents to edit the same project through a shared set of operations. Recording those edits should make a song reproducible, inspectable and undoable.

**The Phase 1 entry checks passed.** Phase 0 includes a streaming 64-frame graph, [four-platform PCM checks](https://github.com/oludotun/alujo/actions/runs/52722915165) and live Windows callback capture. The [results](docs/results/phase0/README.md) separate the headless engine checks from the [later desktop, plugin and launch requirements](docs/02-implementation-plan.md#when-each-phase-0-check-is-due).

## Run the first experiment

Install [Rust with rustup](https://rustup.rs/) and the native build tools for your platform. The repository pins Rust 1.95.0. From a clean checkout, build and run with one command.

```sh
cargo run --locked --release -- probe
```

The probe generates one second of stereo PCM at 44.1, 48 and 96 kHz. A tempo ramp sets the release time of a 440 Hz test tone. The left channel carries the dry signal and the right carries a filtered, saturated version. The command prints a BLAKE3 hash for each rate without accessing audio hardware or writing audio files.

Compare the output with the [reference hashes](tests/golden/phase0/probe.txt). Each rate should match its own reference. Run the tests to check callback sizes of 64, 128, 441 and 1,024 frames as well.

```sh
cargo test --workspace --locked
```

## Reproduce the 60-second test

```sh
cargo run --locked --release -- matrix
```

This renders 96 configurations. Each line lists sample rate, workers, SIMD flag, simulated callback frames and PCM digest. Compare against the [recorded matrix](docs/results/phase0/matrix.txt). Offline rendering processes windows of up to 4,096 frames and retains the final stereo output. Live pulls generate one 64-frame block at a time. The four-platform CI workflow checks a single pass on push. A manual run adds two more clean builds and the next Rust version.

To measure a release build on the current machine, run the two examples below. The first times 64-frame kernels and the old per-operation approach. The second reports the median and range of five full renders per configuration after warmup. Both check the computed samples or hashes.

```sh
cargo run --locked --release --example mix_speed
cargo run --locked --release --example render_speed
```

To diagnose a mismatch, use new output filenames and the same rate for both traces. Each trace takes about 100 MB at 44.1 kHz. A difference exits with a nonzero status and `--dump` replays the specified configuration locally to capture its state and inputs.

```sh
cargo run --locked --release --bin alujo-hash-trace -- record 44100 target/scalar.trace
cargo run --locked --release --bin alujo-hash-trace -- record 44100 target/simd.trace simd
cargo run --locked --release --bin alujo-hash-trace -- compare target/scalar.trace target/simd.trace --dump 44100 target/mismatch.txt
```

The [Windows lab instructions](lab/README.md) cover the silent device capture, optional audible playback, CLAP and VST3 tests, UI benchmarks and native input checks.

## Where to start

| Crate | Current implementation |
| --- | --- |
| [alujo-time](crates/time) | Musical ticks, frames and tempo maps with steps and linear ramps |
| [alujo-dsp](crates/dsp) | Software maths, Philox, floating-point guards and eight-lane arithmetic |
| [alujo-kernel](crates/kernel) | Pipelined offline renderer, live pull engine, test devices, PCM hashing and node traces |
| [alujo-cli](crates/cli) | The `probe`, `matrix` and `alujo-hash-trace` tools |

The [implementation plan](docs/02-implementation-plan.md) explains the design and milestones. The [foundations](docs/spec/foundations.md) define the shared rules. The [feature catalogue](docs/01-research-and-features.md) describes the intended product.

## Contributing and licensing

See [Contributing](CONTRIBUTING.md) for checks and sign-off. The application, including the CLI, is licensed under [GPL-3.0-or-later](LICENSE). The time, DSP and kernel libraries are available under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option. The planned plugin permission is pending review.

The separate UI lab uses GPL-3.0-only for the Slint experiment. The host lab uses GPL-3.0-or-later.

The private [audio maths package](vendor/alujo-libm/README.md) includes [upstream licence notices](vendor/alujo-libm/LICENSE.txt).
