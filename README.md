# Alujo

[![Studio and engine checks](https://github.com/oludotun/alujo/actions/workflows/ci.yml/badge.svg)](https://github.com/oludotun/alujo/actions/workflows/ci.yml)

Alujo is an open-source digital audio workstation in development. The headless studio lets scripts and agents create projects, edit notes and mix tracks, then export and verify the audio. Every committed edit goes into a replayable journal. The [Graphite desktop preview](desktop/README.md) uses the same project and operations.

**Phase 1 song trials passed 10/10.** Two models used the eight MCP tools to produce five songs each. Offline Linux replay verified every Windows master and stem. The [results and open acceptance checks](docs/results/phase1/README.md) cover the scope of that result. [Phase 0](docs/results/phase0/README.md) covers the earlier engine and hardware experiments.

**1 January 2027.** Phase 5 feature work is paused after P5-08 while we investigate [playback stability](docs/results/phase2/playback-stability.md). The desktop remains a preview. Live performance, real-device recording and commercial plugin compatibility still need acceptance testing.

## Try the desktop editor

Run `cargo run --release --locked --manifest-path desktop/Cargo.toml`. The first project opens with a 16-bar beat template. Click steps in the Channel rack, press Space and use **Alt+I** for the collapsible Inspector. The app remembers the Inspector’s width and visibility. [Phase 2 results and remaining checks](docs/results/phase2/README.md) · [Desktop guide](desktop/README.md) · [Audio tests](desktop/AUDIO.md) · [Connect MCP](desktop/IPC.md)

The [Phase 3 desktop preview](desktop/README.md#record-standalone-audio-phase-3-preview) adds multi-input take recovery, grouped comping, audio and time edits, warp, retrospective capture and portable project copies. See the [software checks and remaining hardware tests](docs/results/phase3/README.md).

The [Phase 4 desktop preview](desktop/README.md#use-a-third-party-effect) hosts compatible CLAP and Windows VST3 effects and instruments in isolated processes. It supports automation, presets, channel routing, printing and verified export with frozen plugin audio. See the [offline checks and remaining gates](docs/results/phase4/printing.md).

The [Phase 5A preview](docs/results/phase5/README.md) adds a local worker queue and a **Model manager** in the project menu. The built-in test worker uses synthetic inputs and runs offline. The project menu also includes [Agent access and approvals](docs/results/phase5/access.md) for project tokens, proposal review and revocation. [Audio provenance and C2PA](docs/results/phase5/provenance.md) covers tracing clips and signing audio exports. [Branches and mixer snapshots](docs/results/phase5/versions.md) lets you audition alternatives at matched loudness and merge selected changes. [Contextual comments](docs/results/phase5/comments.md) keep feedback attached to bars, tracks and individual notes as you edit. [AI assistant](docs/results/phase5/assistant.md) adds local and cloud conversations, per-request approval, task budgets and reviewable edits. The [MCP workflow guide](docs/results/phase5/mcp.md) covers all 14 tools, background jobs, permissions and approval.

[Phase 5B music theory](docs/results/phase5/theory.md) adds a shared scale and chord library, voice leading, instrument ranges and score analysis. Try `alujo theory list` or `alujo analyze DIR --harmony`.

## Compare the earlier UI prototypes

On Windows, double-click [Check Alujo UI.cmd](Check%20Alujo%20UI.cmd) from a local checkout. The [walkthrough](lab/ui-checks.md) covers opening both prototypes, checking input and saving observations. The [ZBook report](docs/results/phase0/zbook.md) separates automated measurements from human checks.

## Make a first song

Install [Rust with rustup](https://rustup.rs/) and the native build tools for your platform. The repository pins Rust 1.95.0. Run these commands from the repository root with a new output directory.

```sh
cargo build --locked --release --bin alujo
target/release/alujo testsong target/study --seed 97 --level 3 --bars 8
target/release/alujo overview target/study
target/release/alujo replay target/study
target/release/alujo verify target/study/receipt.json
```

Listen to `target/study/exports/master.wav`. That folder also contains dry and processed layers. The project directory holds the notes and settings in `answers.json`, the journal in `ops.jsonl`, a rebuildable snapshot in `project.json` and the verified export receipt. Verification renders again, checks the decoded files and compares the receipt. Keep a copy of the complete project before changing it or overwriting an export you want to verify later.

## Play and inspect an arrangement

The [six-track example](examples/arrangement.json) uses linked phrases, a high shelf, a reverb return, a fader curve and two master inserts.

```sh
target/release/alujo new target/glass
target/release/alujo apply target/glass examples/arrangement.json
target/release/alujo analyze target/glass --production --json
target/release/alujo play target/glass --check
```

Playback uses the project graph at the song's sample rate. The default device must accept float32 audio with at least two channels. Windows and macOS include playback by default. On Linux install ALSA development headers and build with `cargo build --locked --release --bin alujo --features alujo-cli/playback`. Omit `--check` to avoid recording the stream in memory. Add `--silent` to test without sending audible samples.

See the [follow-up measurements and listening notes](docs/results/phase1/arrangements.md) for the two-model arrangement trials, edit latency and render performance.

## Edit from a script or agent

Use `target/release/alujo new target/song` to start empty. Follow the [batch example](docs/spec/phase-01-ops.md) or connect a local MCP client over stdio using the absolute path of the release executable and arguments `["mcp", "/absolute/path/to/song"]`. On Windows the executable ends in `.exe`. Set `ALUJO_AGENT_TOKEN` in the MCP server's private environment using a [project token](docs/results/phase5/access.md). Without a valid token all project tools are denied. The server acts on one project and exits when the client closes stdin.

- Inspect the arrangement with `overview`, `query`, `library` and `describe_ops`.
- Send the same batch to `preview` and then `apply`. Include the revision from the overview as `base`.
- Call `analyze` to find potential mix problems. Call `render` with `{"verified":true,"stems":true,"lufs":-16,"tp":-1}` for a measured 24-bit export.
- Append `--json` to CLI commands for machine-readable replies. Use `--help` for commands or `ops notes.write` for one operation.

See the [operation catalogue](docs/spec/phase-01-ops-reference.md), [instrument and effects controls](docs/spec/phase-01-engine.md), and [import, export and collection guide](docs/spec/phase-01-formats.md). MP3, FLAC and Ogg/Vorbis import and FLAC export work without FFmpeg.

## Reproduce the Phase 0 probe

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
| [alujo-studio](crates/studio) | Project edits, storage, imports, offline graph, analysis, generation and verified export |
| [alujo-cli](crates/cli) | Studio commands, stdio MCP server and Phase 0 probes and traces |

The [implementation plan](docs/02-implementation-plan.md) explains the design and milestones. The [foundations](docs/spec/foundations.md) define the shared rules. The [feature catalogue](docs/01-research-and-features.md) describes the intended product.

## Contributing and licensing

See [Contributing](CONTRIBUTING.md) for checks and sign-off. The application, including the CLI, is licensed under [GPL-3.0-or-later](LICENSE). The time, DSP, kernel and studio libraries are available under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option. The planned plugin permission is pending review.

The separate UI lab uses GPL-3.0-only for the Slint experiment. The host lab uses GPL-3.0-or-later.

The private [audio maths package](vendor/alujo-libm/README.md) includes [upstream licence notices](vendor/alujo-libm/LICENSE.txt).
