# Alujo isolated plugin host

The [software validation report](../docs/results/phase4/validation.md) covers release and diagnostic results separately. The [VST3 and timing retest](../docs/results/phase4/revalidation.md) includes the current Windows crash-hour procedure.

Phase 4 development build · [Design](../docs/spec/phase-04.md) · [Measurements and open checks](../docs/results/phase4/host.md)

The [desktop preview](../desktop/README.md#use-a-third-party-effect) uses this workspace for CLAP and Windows VST3 instruments and effects. The helper can also run headless against synthetic input. It never opens the audio device. See [desktop checks and limits](../docs/results/phase4/desktop.md).

## Run a trusted gain example

The helper loads native code with your account's permissions. Process isolation lets the engine survive faults. It provides no security sandbox. Use trusted binaries only. Run these examples from the repository root in PowerShell 7 with the [pinned fixtures](../lab/fixtures.ps1) present. If missing, create the `target` directory and run `./lab/fixtures.ps1` first.

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$env:CARGO_TARGET_DIR = "$PWD/target/phase4-isolated"
cargo build --release --locked --manifest-path plugins/Cargo.toml --workspace
$probe = "$env:CARGO_TARGET_DIR/release/alujo-plugin-probe.exe"
& $probe target/gain.clap org.rust-audio.clack.gain 480 2 1000
./plugins/measure.ps1 -Probe $probe -Gain "$PWD/target/gain.clap"
```

The positional arguments are library path, exact CLAP ID, frames, repeated instances and measured blocks. The driver uses stereo at 48 kHz. It loads the sibling `alujo-plugin-host` executable and prints JSON. Sixteen warm-up blocks precede measurement. A one-second worker timeout allows slow calls to appear in the distribution. Compare `over_budget` and `max_ns` against the device period. The driver reports changes from the input because the reference gain defaults to unity. Other effects can change every block.

## Engine interface

- [Bridge](bridge/src/lib.rs) owns no plugin library. The engine constructs a validated `Plan` from trusted absolute paths and IDs. A plan describes one chain in one child. Separate plans have separate processes. Each call covers a complete device period of planar float32 samples in channel order. Use 512 frames for offline experiments.
- [Supervisor](bridge/src/supervisor.rs) launches, waits, stops, reaps and restarts the child. Use `Host::process` only on workers. Direct mode returns the current period. Buffered mode primes with silence and returns the previous period. The graph must account for `latency_frames()`. Consume `parameters()` before the next call.
- [Device adapter](bridge/src/buffered.rs) moves a new direct host to its own worker via `into_buffered()`. Keep `Control` on the control thread. Give the device side only `Port` and preallocated input and output slices. Call `cycle` once per period. Three reusable packets circulate between the port and worker. The port accepts only the immediately preceding period. Its one-period delay is the same as worker-side buffered mode. Use one buffering method at a time.
- Missing audio fades the last sample of each channel to zero over one period. Each further miss stays silent. Eight consecutive misses suspend the chain. The supervisor discards a late return before submitting again. A crash or malformed reply stops processing. An explicit `restart(false, timeout)` allows at most three consecutive faults before a manual restart is required. A successful block clears the streak. Restart reloads the last successful single-instance save or restore checkpoint. The desktop rebuilds from the committed device and reapplies stable parameter IDs. For a buffered port, retire and recreate the pair on a control thread.
- [Child](host/src/main.rs) matches the exact CLAP ID, checks the input, note ports and requested output bus, activates once and processes the chain in order. Parameter IDs and offsets are preserved. Global parameter feedback is bounded and ordered. The child services main-thread callbacks between blocks and while idle. Dynamic reconfiguration fails closed.

- [Windows VST3](host/src/vst.rs) enumerates audio classes and binds the selected 16-byte ID encoded as uppercase hex in ABI byte order. The child owns the module, processor and optional controller, passes normalized parameter queues with sample offsets and uses bounded streams for component and controller state. The VST3 test fixture without any state bytes uses parameter recall.
- [Desktop](../desktop/src/plugins.rs) can group adjacent direct effects by type, maker or track chain. Individual hosting remains available. Registration is local. A journal device records format, ID, display name, binary digest, parameter map and optional state digest. Each edit builds a candidate in a disposable worker before publishing the immutable asset and submitting a revision-checked operation. Desktop export prints the required audio in 512-frame periods first. Deterministic verification reads frozen PCM and never opens an executable. See [offline checks](../docs/results/phase4/printing.md).

## Protocol version 3

Single-instance control messages describe the selected library, save or restore state and open a Windows editor. Indexed restore initializes grouped stages. Parameter ID 0xffffffff identifies a packed note event with key, gate, velocity and voice ID. The receiver checks the range and rejects noninteger payloads. Each reuses the idle slots with a bounded byte count of at most 1 MiB. Scans have a 30-second startup and description budget. Audio and control requests cannot overlap.

[Two fixed slots](bridge/src/wire.rs) contain the request and response. Each has a 16-word header, 256 five-word parameter records and space for 64 × 4,096 samples. The engine initializes a bounded JSON hello with the plan before launch. The child acknowledges with a versioned ready header. The first processing request uses sequence 2. There is at most one outstanding block. A release store publishes the sequence after all fields. Only local validated dimensions determine offsets. Each peer copies atomic 32-bit words to private memory and verifies the sequence, rate, dimensions, timestamps, parameter targets and finite values. The plugin receives private slices only.

[Windows](bridge/src/windows.rs) uses a page-file section and two auto-reset events with random session-local names. The child waits for the first signal until the engine has enrolled it in a private kill-on-close job. Both sides also wait on their peer's process handle. For positive reply budgets up to 100 ms the supervisor includes a private high-resolution timer when available. It retains the bounded millisecond timeout as a fallback. Zero-time polls never arm the timer. [Unix](bridge/src/unix.rs) uses POSIX shared memory with mode 0600 and an inherited socket pair. The child unlinks the name before loading code. The supervisor checks the actual deadline after waking. The callback never waits for the process.

## Checks

```powershell
cargo fmt --manifest-path plugins/Cargo.toml --all --check
cargo clippy --manifest-path plugins/Cargo.toml --locked --release --workspace --all-targets -- -D warnings
cargo test --manifest-path plugins/Cargo.toml --locked --release --workspace --all-targets
cargo deny --manifest-path plugins/Cargo.toml --locked check
```

For opt-in Windows integration tests use the pinned checkout, normal gain library and cached dependencies prepared by `lab/fixtures.ps1`. The Python scripts build fresh disposable copies.

```powershell
cargo build --manifest-path target/fixture-clack/Cargo.toml --locked --release -p clack-plugin-polysynth
Copy-Item "$env:CARGO_TARGET_DIR/release/clack_plugin_polysynth.dll" target/polysynth.clap
$env:ALUJO_TEST_SYNTH = "$PWD/target/polysynth.clap"
$env:ALUJO_TEST_CLAP = "$PWD/target/gain.clap"
$env:ALUJO_TEST_VST3 = "$PWD/target/gain.vst3"
$env:ALUJO_TEST_VST_STATE = python plugins/state_fixture.py
$env:ALUJO_TEST_LATENCY = python plugins/state_fixture.py --variant latency
$env:ALUJO_TEST_OFFSETS = python plugins/fixture.py
$env:ALUJO_TEST_STALLED_CLAP = Join-Path (python lab/midcall_fixtures.py) 'gain.clap'
cargo test --manifest-path plugins/Cargo.toml --locked --release -p alujo-plugin-host --test gain -- --ignored --nocapture --test-threads=1
```

[CI](../.github/workflows/plugins.yml) covers the bridge on Windows, Linux and macOS and the real fixture tests on Windows. The [lockfile](Cargo.lock) pins dependencies. Clack host and extensions, Serde, serde_json, getrandom, crossbeam-queue, windows-sys, libc and the test allocation counter use MIT or Apache-2.0. The [licence policy](deny.toml) records exceptions for libloading (ISC) and unicode-ident (Unicode-3.0). The kernel is a test-only dependency.
