# Phase 0 hardware experiments

Run these experiments on Windows x64 with the pinned Rust toolchain, MSVC and PowerShell 7. Commands below start at the repository root. This independent workspace keeps UI and plugin dependencies out of the core. Its lockfile pins the lab dependencies. Its cargo-deny policy targets Windows, admits the GPL Slint option and reports duplicate transitive versions as warnings. The core policy still denies duplicates and disallows GPL code in the libraries.

## Audio and plugin isolation

```powershell
cargo build --manifest-path lab/Cargo.toml --locked --release -p alujo-host-lab
./lab/fixtures.ps1
lab/target/release/alujo-host-lab.exe bench
lab/target/release/alujo-host-lab.exe capture
lab/target/release/alujo-host-lab.exe stress
```

The script checks out the [Clack gain example](https://github.com/prokopyl/clack/tree/27ca28391b57a61bad4bb5099288a7bf9247350d/plugin/examples/gain) and builds the gain example from the [vst3 0.3.0 crate](https://crates.io/crates/vst3/0.3.0). Both are MIT or Apache-2.0. Only use these two trusted examples. The custom child is a Windows test fixture with a fixed bus configuration. It lacks the features and hardening of a general-purpose plugin host.

The benchmark measures one chain per child. Each row gives backend, format, frames, instance count, median, 99th percentile and maximum microseconds for 1,000 synchronous round trips following 50 warmups. Every output block must equal the varying unity-gain input. The direct host uses a file mapping and two auto-reset events. The plughost test uses its own helper and shared transport. Both keep blocking work off the device thread.

The default device must support stereo or more channels in float32. Setup prepares the event lists, six one-shot samples, delay lines and capture space. After at least 250 ms of silence the callback generates the live graph on its own thread. Unused frames carry over to the next callback. It records the native bus before adding the optional plugin return and muting the monitor. The optional `play` command makes the fixture audible.

After stopping the stream the lab renders the same duration offline in scalar mode and compares hashes. It reports generated blocks, minimum and maximum device sizes, peak processing time, overruns, non-finite node flags, backend errors and predicted playback gaps greater than 2 ms beyond the previous buffer duration. Startup gaps are reported separately.

Stress alternates CLAP and VST3 helpers 100 times per backend. Each plays five processed blocks through a one-block mailbox. After submitting the last block the control thread kills the helper and checks for continued callback progress. Native PCM must match the offline reference over the capture. This test stops the helper after a return. For the separate [mid-call crash test](../docs/results/phase4/README.md), build the instrumented fixtures with `python lab/midcall_fixtures.py` and pass the resulting folder to the host's `midcall` command. Neither test measures analog output.

## UI

On the ZBook, double-click [Check Alujo UI.cmd](../Check%20Alujo%20UI.cmd) in the repository root. See the [step-by-step instructions](ui-checks.md) and [current measurements](../docs/results/phase0/zbook.md).

```powershell
cargo build --manifest-path lab/Cargo.toml --locked --release -p alujo-ui-lab
lab/target/release/alujo-ui-lab.exe egui IntegratedGpu 300
lab/target/release/alujo-ui-lab.exe slint IntegratedGpu 300
lab/target/release/alujo-ui-lab.exe hybrid IntegratedGpu 300
```

Repeat with `DiscreteGpu` where available. The benchmark prints the selected adapter and backend. The hybrid version uses egui for labels, meters and the selection rectangle, with one instanced wgpu draw for the clips, waveforms and notes. The clock includes CPU drawing, GPU submission and a fence waiting for GPU completion. It excludes the inter-frame sleep and desktop presentation. 12 warmup frames precede each sample. Scripted positions advance on a 60 Hz clock even if the renderer misses a frame.

Run `powershell.exe -NoProfile -File lab/check-ui-scales.ps1` to capture all three renderers at all three scales on the integrated GPU. The script checks the dimensions and samples the title, clips and notes for blank regions. It writes images, logs and a CSV to a new folder under `target/ui-scales/`. Those one-second runs are for inspection. Use the five-minute commands for performance.

For a scaled frame capture, append `1`, `1.5` or `2` and an unused PNG filename after the duration. For example, `lab/target/release/alujo-ui-lab.exe hybrid IntegratedGpu 2 1.5 target/hybrid-150.png` captures a 1920 × 1200 frame outside the timing loop.

In an interactive Windows session, run `powershell.exe -NoProfile -STA -File lab/check-ui-controls.ps1` for a Windows UI Automation smoke test. It opens the egui and Slint prototypes in turn, checks their two windows, invokes each numbered button, enters text, changes three sliders and reads back their values. It closes only the instances it started. This is separate from the human checks.

Use `egui inspect` or `slint inspect` in place of the timing arguments to launch the two-window input checks. Tab through the inspector with a screen reader and check the three item buttons and changing numbers. Enter a composed name in the text field. Use the trackpad and a pen on the scroll, zoom and selection sliders. Check focus transfer between windows. Record OS, device, scale, spoken output and failures. The inspector tests sample controls. It does not make thousands of painted items independently navigable.
