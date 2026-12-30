# Alujo

[![Phase 0 checks](https://github.com/oludotun/alujo/actions/workflows/ci.yml/badge.svg)](https://github.com/oludotun/alujo/actions/workflows/ci.yml)

Alujo is an open-source digital audio workstation in development. The goal is for musicians and software agents to edit the same project through a shared set of operations. Recording those edits should make a song reproducible, inspectable and undoable.

**Phase 0 is underway.** The first executable is a command-line test of native audio rendering. There is no desktop editor or playback device integration yet.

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

CI checks Windows x64, Linux x64, Linux ARM64 and macOS ARM64 against the same reference. The full [Phase 0 experiment](docs/spec/phase-00.md) still needs a 60-second arrangement, SIMD, multiple worker counts and repeated clean builds. UI and plugin isolation experiments are also pending.

## Where to start

| Crate | Current implementation |
| --- | --- |
| [alujo-time](crates/time) | Musical ticks, frames and tempo maps with steps and linear ramps |
| [alujo-dsp](crates/dsp) | Pinned software maths and high-precision reference tests |
| [alujo-kernel](crates/kernel) | Scalar rendering in 64-frame blocks, callback buffering and PCM hashing |
| [alujo-cli](crates/cli) | The `alujo probe` command |

The [implementation plan](docs/02-implementation-plan.md) explains the design and milestones. The [foundations](docs/spec/foundations.md) define the shared rules. The [feature catalogue](docs/01-research-and-features.md) describes the intended product.

## Contributing and licensing

See [Contributing](CONTRIBUTING.md) for checks and sign-off. The application, including the CLI, is licensed under [GPL-3.0-or-later](LICENSE). The time, DSP and kernel libraries are available under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option. The planned plugin permission is pending review.
