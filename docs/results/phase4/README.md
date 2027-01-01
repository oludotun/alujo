# Phase 4 entry check · plugin host isolation

**Compatibility remains open, 1 January 2027.** All 50 slots in the [commercial roster](gate.csv) are pending. The [supplemental retest](revalidation.md) had 22 of 86 entries pass both the stability probe and project check. These entries do not count towards the 45-of-50 target.

The [compatibility investigation](compatibility-investigation.md) accounts for all 86 entries, compares the selected controls and identifies the Audio Units requirement for the commercial roster. The [revised diagnostics](compatibility-investigation.md#revised-diagnostics) preserve strict failures, compare equally prepared instances and check delayed output separately. The third-party retest is outstanding.

See the [VST3 and timing retest](revalidation.md) for the follow-up to the first software hour.

**Deferred pending hardware.** Repeat the [plugin crash exercise](../../spec/phase-04.md#gate-procedure) with an external output and independent loopback capture when connected. Verify the unaffected signal for gaps. Repeat the plugin-free transfer on a second computer when available. Development continues under the [project plan](../../02-implementation-plan.md#7-phases).

See the [hardware-independent validation report](validation.md) for the later Windows and Linux evidence, including third-party failures and release gates.

See the [Phase 4 review and regression results](review.md) for the latest Windows checks and remaining gates.

For the initial Phase 4 implementation, see the [first isolated CLAP host results](host.md) and [offline plugin, routing and export checks](printing.md).

**Passed on Windows x64, 31 December 2026.** The [entry procedure](../../spec/phase-00.md#before-phase-4) requires 100 confirmed mid-call kills per backend. Two runs each completed 200 per backend in alternating order, 100 per format, giving 800 confirmed terminations in total. Every trial observed a native callback during the blocked call and another after process exit. The [first transcript](midcall.txt) and [repeat after the final desktop changes](midcall-repeat.txt) include every trial. Both used the same isolated host binaries.

| Backend | CLAP | VST3 | Live frames | Callbacks | Peak callback | Active errors / gaps over 2 ms / overruns | PCM vs offline |
|---|---:|---:|---:|---:|---:|---|---|
| Direct clack-host and vst3 · first | 100 | 100 | 395,520 | 824 | 317 µs | 0 / 0 / 0 | Exact |
| plughost · first | 100 | 100 | 590,400 | 1,230 | 398 µs | 0 / 0 / 0 | Exact |
| Direct clack-host and vst3 · repeat | 100 | 100 | 404,160 | 842 | 529 µs | 0 / 0 / 0 | Exact |
| plughost · repeat | 100 | 100 | 624,000 | 1,300 | 683 µs | 0 / 0 / 0 | Exact |

All four live graphs ran at 48 kHz with 480-frame shared callbacks, zero node faults and 200 verified plugin returns mixed before the respective terminations. Each stream had **two predicted timing discontinuities during initial silent priming**. These are recorded separately. The active gap detector compares consecutive CPAL playback timestamps to the preceding buffer duration with a 2 ms allowance. Smaller discontinuities can escape detection. The native PCM comparison covers every pre-mix stereo frame before application mute. It cannot establish analog continuity, the sound of a failed plugin or isolation for arbitrary vendor plugins.

## Trial design

1. Build fresh copies of the pinned CLAP and VST3 unity-gain examples and insert [a non-returning branch](../../../lab/midcall_hook.rs) at zero-based sample 63. Only a sentinel value in the test input triggers it. Original sources and normal gain binaries stay unchanged.
2. Start the real-time Phase 0 native graph with the monitor muted. Load a new helper, verify one processed block bit for bit and wait for the callback to consume that return.
3. Send the trigger and wait for the plugin itself to create a marker in a fresh directory named for the child PID. The branch remains inside the sample loop. An orphan exits with code 88 after 15 seconds. Marker creation failures and watchdog exits fail the trial.
4. Observe advancing callbacks while blocked. Kill only the owned child through the direct handle or the plughost canceller. Require an unsuccessful OS exit and either an unsignalled direct reply or a cancelled plughost call. Both must precede successful processing of the trigger. Require further native progress.
5. Stop each stream and independently render the same length in scalar mode. Compare hashes and verify live block counts, errors, timing gaps, overruns and fault masks. Inspect [the controller](../../../lab/host/src/midcall.rs) and [the capture code](../../../lab/host/src/player.rs).

## Reproduce

Use the [lab setup](../../../lab/README.md) on Windows with the pinned fixture checkout and dependencies already present. Run from the repository root in PowerShell 7. No production or user plugins are needed.

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
cargo build --manifest-path lab/Cargo.toml --offline --locked --release -p alujo-host-lab
$fixtures = python lab/midcall_fixtures.py
lab/target/release/alujo-host-lab.exe midcall $fixtures > target/midcall.txt
python tools/check_midcall.py target/midcall.txt
```

Each CSV-style row records the backend, trial number, format, helper PID, callback counts at marker detection, during the blocked call and after exit, followed by the OS exit code. Run `python tools/check_midcall.py` with no arguments to verify the first archive. Run `python tools/check_phase0.py` to check both archives alongside the Phase 0 evidence. These checks do not open a device or kill processes.

| Tested binary | SHA-256 |
|---|---|
| Lab host | `b9610d5c69a0a04d127f28c4b0427d624f072926079d254256deceadab40029b` |
| Instrumented CLAP | `2b672672aa6ea5d5d14f8762d11fe39b4058c4597ae49c5e82d56c5cc2b756ee` |
| Instrumented VST3 | `176465c5fbff9c68c8ccb61d4aa94a4816509a32bd082cc651b3997cc303cec6` |

This clears the lab prerequisite for development. Production plugin hosting, scanning, saved state, recovery and the full Phase 4 gate remain separate work.
