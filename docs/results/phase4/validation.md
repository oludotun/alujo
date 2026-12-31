# Phase 4 software validation · Windows x64 · 31 December 2026

This is the original baseline. See the [VST3 and timing retest](revalidation.md) for the production fixes and the repeat procedure.

**Acceptance remains open.** These checks use release commit `026b0b0`, an extracted Windows package and separate local test executables. No device stream, user project, installed plugin, paid licence or external publication was used. The host SHA-256 was `e625f599747b441f76d181590b1e3159adc14e9c68ee22c08c1c29ba48c60252`. The [phase requirements](../../spec/phase-04.md) distinguish the release gate from development tests.

## One-hour crash exercise

**Timing failed. Recovery and sample comparisons passed.** [Full transcript](crash-hour.txt) · [test](../../../plugins/bridge/src/endurance.rs) · [independent transcript check](../../../plugins/check_hour.py)

From 20:11 to 21:11 WAT the idle-priority Windows release harness ran two independent helper threads and a native graph on a software clock. Each lane processed 90,000 stereo periods of 1,920 frames at 48 kHz. The native lane repeated a one-second graph, comparing every frame against a scalar reference. Both helpers processed changing input and committed a gain edit every seven seconds. Once per minute the harness picked one host at random and terminated only its own child by handle after a successful block. This tests between-block termination. The [earlier mid-call tests](README.md) cover interrupted processing.

| Lane | Confirmed restarts | Late periods | Worst completion from scheduled start |
|---|---:|---:|---:|
| CLAP | 30 | 6 | 55.921 ms |
| VST3 | 30 | 6 | 56.526 ms |
| Native | 0 | 1 | 52.084 ms |

All 60 child exits were confirmed. Each replacement returned the exact gain without resending it and the same saved bytes. The oldest recovered checkpoint was 6.040 seconds old. Recovery ranged from 23.165 to 51.975 ms. Seven recoveries took more than one period. All 172,800,000 native frames matched with zero graph faults. The software clock allowed late work to finish and checked timing separately, so sample equality cannot establish uninterrupted playout.

The native lane exceeded its 40 ms budget by 12.084 ms once. The transcript records totals, without the individual late block numbers. It cannot establish whether those periods coincided with restarts or whether a delayed thread wake caused them. These are software deadline misses. The test cannot measure device dropouts. The archived run must return a nonzero status from the transcript checker. Follow-up instrumentation now records block index, wake delay and processing time for late periods. The acceptance threshold remains zero late periods.

The [instrumented one-minute follow-up](crash-burst.txt) alternated one kill per second for 60 restarts. All 2,880,000 native frames and gain checks passed. There were no late periods. Worst completions were 15.208 ms for CLAP, 15.008 ms for VST3 and 5.177 ms for native. This did not reproduce the long-run misses and leaves their cause open.

## Compatibility

The [supplemental results](supplemental.csv) cover 86 rows from 49 locally built Windows modules. These are 69 accepted classes and 17 blocked modules. One file can contain several classes. Some factories contain additional classes the scanner omitted, including two of the seven reference CLAP classes. The table counts only returned rows. It covers 22 CLAP and 64 VST3 rows, including SDK examples. It does not substitute for a panel of 50 independent commercial products.

| Packaged repeatability result | Consistent non-silent project match | Other project outcome | Total |
|---|---:|---:|---:|
| Stable | 13 | 1 | 14 |
| Varies | 0 | 5 | 5 |
| Fails | 35 | 15 | 50 |
| Blocked | 0 | 17 | 17 |
| Total | 48 | 38 | 86 |

- **Packaged probe.** `--plugin-report` uses fresh hosts and ten-second buffers. It exercises a parameter when available, tests state separately without resending overrides, and classifies errors, including timeouts, as failures. A failed probe alone cannot identify a plugin defect.
- **Project test.** [The diagnostic](../../../desktop/src/plugins/integration_matrix.rs) uses the desktop library and the packaged helper. Each class gets a fresh one-second project with test notes or a native input source. It edits and automates the first continuous parameter when available, commits, prints, drops the store, reopens, checks assets and project hash, checkpoints again, then prints in a fresh host. A match requires non-silent audio, exact before/after samples and the same PCM digest across all three independent runs. Of 48 matches, 45 exercised automation. There were 15 CLAP and 33 VST3 matches. Program parameters, the selected control, input signal, duration and initialization differ from the packaged probe, so the two columns answer different questions.
- **Exceptions.** Fifteen VST3 classes failed the initial edit in every run. Four MDA classes had inconsistent outcomes. Tracker always differed and SyncDelay returned silence during the one-second check. In one Overdrive run, reprinting stopped with a graph error at frame 448. That error can indicate a failed host return. It does not prove the vendor emitted a nonfinite sample. The 17 blocked modules include unsupported layouts. For example, ZamGateX2 and ZamCompX2 have three input channels. The scanner also rejected the SDK UTF-16 example. Keep these visible in the denominator.
- **Identity.** Four DISTRHO examples share the CLAP ID `studio.kx.distrho.MVerb`. Their file digests distinguish them. Never use a class ID alone to join these results.

### VST3 investigation

[Controlled comparison](vst3-diagnostic.csv) on 11 affected classes, with the same plugin files. A disposable diagnostic helper logged its own failures. The packaged helper and release source stayed unchanged.

1. The reviewed build rejected the edit for all 11. The host's [state stream](../../../plugins/host/src/vst/stream.rs) returned failure on partial reads. The [SDK memory stream](https://github.com/steinbergmedia/vst3_public_sdk/blob/586dc5e6c8012c3e4b01c79389375cbe96bdb1da/source/vst/utility/memoryibstream.h) reports bytes read and allows short reads. The DISTRHO implementations request chunks larger than some state blobs.
2. Treating nonempty short reads as successful when the caller requests a byte count let all 11 progress to printing. All 11 then stopped with a reconfiguration request. The helper recorded a parameter-value refresh flag of 4. The [current handler](../../../plugins/host/src/vst.rs) stops processing for every restart flag.
3. In the diagnostic copy only, treating flag 4 alone as a parameter refresh while retaining the other restart and latency checks gave three exact project matches per class. Nine also passed the packaged probe with that helper. 3 Band EQ and 3 Band Splitter still failed state-only audio comparison. These results do not change the release counts. A production fix should cover editor updates, byte counts, empty reads, combined restart flags and latency-change regressions.
4. Separate diagnostics reported feedback overflow for MDA SpecMeter and reconfiguration for MDA TestTone and Test Multiple Program Changes. Advanced Tutorial still failed its edit. Keep verified export dependent on valid frozen audio.

## Test sources

Only source builds were used for the extra modules. No executable plugin, factory content or commercial preset is included in the repository.

- [Steinberg VST 3 SDK 3.8.1 build 84](https://github.com/steinbergmedia/vst3sdk/tree/3cdf9ca5d1f5b1b21e0a86832aa4abe55607bd96) with the matching base, cmake, pluginterfaces and public.sdk revisions. Built eleven example targets without VSTGUI, automatic links, hosting examples or post-build validator runs.
- [CLAP reference plugins 1.0.1](https://github.com/free-audio/clap-plugins/tree/8cc0c1463d44982c5879ab79c3c6791aafa9489b), headless. The disposable build added one-byte lookahead and character reads to the stream adapter for YAS under MSVC. Treat those five reported classes as modified examples.
- [DPF-Plugins 1.7](https://github.com/DISTRHO/DPF-Plugins/tree/0e6116c77e7d341306cdf8db827c2c2c3ec031d9) with its included framework. Built 13 DSP targets in both formats, including four Max Gen projects with an MSVC double-epsilon definition.
- [ZamPlugins 4.5](https://github.com/zamaudio/zam-plugins/tree/84a658153934b0a42c0eb39317db946b5f12caa7) with its pinned DPF submodule. Built seven VST3 and four CLAP DSP targets. Supplied unsigned integer type aliases for ZamChild670. ZamChild670, ZamPiano and ZamSynth lacked CLAP IDs for that build and are included only as VST3. These project builds omit custom UIs.

## Isolated tests

- The Windows and Linux bridge suites passed malformed-message, maximum layout, timeout, late reply, restart, suspension and buffered caller allocation checks. Linux used static musl executables under Alpine 3.22.1 on Docker Desktop. The isolated container had no remaining shared memory names after the tests.
- [Mixed lifecycle](../../../plugins/host/tests/lifecycle.rs) performed four warmups and 24 measured cycles. Each loaded a 100-instance chain alternating CLAP and VST3 gain, checked 32 stereo blocks and closed the child. The parent returned to 80 handles every time. Its private memory rose from 1,122,304 to a measured peak of 1,634,304 bytes and ended at 1,613,824 bytes. This bounds the observation to the tested cycles.
- The four stable pinned fixtures kept their project hashes and settings on reopen. Three reproduced identical state bytes. The stateless VST3 gain retained its parameter override. [Two disposable editors](../../../plugins/editor_fixture) exercised Win32 attach, resize and close with an edit to 0.375. Both exited deliberately on the next resize. After reopening, each restored the committed bytes and exact gain without parameter replay. This exercises crash recovery of committed edits. It does not capture unsaved changes inside an open editor.
- A scanner fixture attempted a 60-second stall. The packaged scanner blocked it at its 30-second limit and the following CLAP gain passed. The full pair finished in 30.81 seconds.
- [Background scan with filter input](../../../desktop/src/plugin_panel/scan_test.rs) processed 500 hard-linked file paths backed by two binaries. The headless Devices panel accepted four typed characters as results arrived. It retained 475 good and 25 blocked entries after reload. Of 604 simulated UI frames, 600 exposed gain controls. Processing took 15.95 ms at p99 and 35.00 ms maximum, excluding the 32 ms sleep between iterations. The run took 21.84 seconds. This exercises the browser and scanner, without measuring GPU presentation or the full application.
- All 65 enabled desktop library and 32 enabled desktop application tests passed in the Windows release build. Strict Clippy passed for desktop and plugins. The plugin dependency check passed offline. CI configuration extends the scheduled and manual Windows fixture checks. No remote CI job was started.

## Plugin-free transfer

The extended [portable instrument case](../../../desktop/src/plugins/integration.rs) prints 480,000 frames of a synthetic CLAP instrument through an automated process-dependent VST3 effect. A private ZIP included the CLI builds, receipt, journal, project, two required prints and WAV. Both extracted CLIs verified the same master PCM digest `f77be44bd3971814f576ee753f4dd80275dbb2fa1715933c3191baf0c8e5bd1a`. A new export may have a different digest.

The [Linux check](../../../plugins/check_portable.py) streams the static CLI and only the six project files into an unprivileged, network-disabled container with no host mounts. The verifier rejected independent single-byte changes to each print and the WAV with exit code 3. The original verified again after restoring the bytes. This crosses operating systems on one computer. Independent physical-machine verification remains open.

## Release gate

The [preselected test list](gate.csv) reserves 10 CLAP, 25 VST3 and 15 Audio Units slots across 33 maker labels before formal testing. The list is a proposed test population, with version, licence availability and support for the requested configuration still to be confirmed. Examples of selection references include [u-he](https://u-he.com/news/2024/08/mpe-released/), [Surge](https://surge-synthesizer.github.io/downloads/), [TAL](https://tal-software.com/Products/TAL-U-NO-LX), [Steinberg](https://www.steinberg.net/vst-instruments/halion/) and [Soundtoys](https://www.soundtoys.com/product/Decapitator/). Confirm licences and lock the builds before collecting results. Keep unavailable slots visible. Record licensing and window behavior by hand, including protected plugins. The formal target is 45 complete passes and publication of all 50 outcomes. No formal pass is claimed.

Remaining checks include macOS hosting and Audio Units, licensed plugin and editor interaction, independent machine transfer, live device continuity and open-editor checkpoint age. No site was published. [Other implementation limits](printing.md#operating-limits) still apply.

## Reproduce the additional checks

Use the pinned fixtures from [the host setup](../../../plugins/README.md#checks). Run PowerShell 7 in the repository root. Use a private trusted folder containing only `gain.clap`, `gain.vst3`, `polysynth.clap`, `stable.vst3`, `crash.vst3`, `fails.vst3` and `varies.vst3` as built in [the Windows workflow](../../../.github/workflows/plugins.yml). The fixture workflow runs the report before copying the two editor probes. The example below assumes standard Cargo target directories.

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$work = (New-Item -ItemType Directory "target/validation-$([guid]::NewGuid())").FullName
$env:ALUJO_FIXTURES = (Resolve-Path target/trusted).Path
$env:ALUJO_TEST_CLAP = "$env:ALUJO_FIXTURES/gain.clap"
$env:ALUJO_TEST_VST3 = "$env:ALUJO_FIXTURES/gain.vst3"
$env:ALUJO_TEST_VST_STATE = "$env:ALUJO_FIXTURES/stable.vst3"
cargo build --manifest-path plugins/Cargo.toml --release --locked --bin alujo-plugin-host
$env:ALUJO_TEST_HOST = "$PWD/plugins/target/release/alujo-plugin-host.exe"
cargo test --manifest-path plugins/Cargo.toml --release --locked -p alujo-plugin-host --test lifecycle -- --ignored --nocapture
cargo test --manifest-path plugins/Cargo.toml --release --locked -p alujo-plugin-bridge --lib crash_smoke -- --ignored --nocapture
Copy-Item (python plugins/fixture.py --editor) "$env:ALUJO_FIXTURES/editor.clap"
Copy-Item (python plugins/state_fixture.py --variant editor) "$env:ALUJO_FIXTURES/editor.vst3"
foreach ($case in 'stable_project_state','editor_resize_and_crash_recall','portable_instrument') {
    $env:ALUJO_HOME = "$work/$case"
    cargo test --manifest-path desktop/Cargo.toml --release --locked --lib $case -- --ignored --nocapture
}
```

For the opt-in wall-clock run, keep the same environment. Only the two new fixture children can be terminated by this test.

```powershell
cargo test --manifest-path plugins/Cargo.toml --release --locked -p alujo-plugin-bridge --lib crash_hour -- --ignored --nocapture > "$work/hour.log"
python plugins/check_hour.py "$work/hour.log"
```

Use the separate `crash_burst` filter in place of `crash_hour` for the one-minute run. The transcript checker requires the full hour.

For cross-OS verification, use a local Docker Linux engine with `alpine:3.22.1` already available and the Rust `x86_64-unknown-linux-musl` target installed.

```powershell
$env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = 'rust-lld'
cargo build --locked --release --target x86_64-unknown-linux-musl -p alujo-cli --bin alujo
python plugins/check_portable.py target/x86_64-unknown-linux-musl/release/alujo "$work/portable_instrument/relocated"
```

To collect project results for additional trusted builds, set `ALUJO_FIXTURES` to their dedicated folder. Run the command below three times with separate settings directories. Inspect every JSON line, including errors. The test's exit status indicates that the collector ran, independent of individual plugin results. Compare file digest, class ID, stage and PCM digest across runs. The preset and editor builds omit commercial UI validation.

```powershell
$env:ALUJO_HOME = "$work/matrix-$([guid]::NewGuid())"
cargo test --manifest-path desktop/Cargo.toml --release --locked --lib recall_matrix -- --ignored --nocapture
Get-Content "$env:ALUJO_HOME/recall.jsonl" | ConvertFrom-Json | Group-Object stage
```
