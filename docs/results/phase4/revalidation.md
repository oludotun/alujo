# Phase 4 VST3 and timing retest · Windows x64 · 31 December 2026

**Software hour passed.** Between 21:23:13 and 22:23:13 WAT, all three lanes completed 90,000 periods each at 48 kHz with 1,920 frames per period. The [repeat transcript](crash-hour-retest.txt) passed the [independent checker](../../../plugins/check_hour.py). The same checker still rejects the [first hour](crash-hour.txt).

| Lane | First hour late periods | Repeat late periods | Repeat worst completion from scheduled start | Peak wake delay | Peak work after wake |
|---|---:|---:|---:|---:|---:|
| CLAP | 6 | 0 | 13.278 ms | 12.590 ms | 9.327 ms |
| VST3 | 6 | 0 | 13.985 ms | 13.762 ms | 9.063 ms |
| Native | 1 | 0 | 13.747 ms | 12.547 ms | 9.196 ms |

All 60 randomly selected helper terminations recovered the exact gain and saved bytes, 32 CLAP and 28 VST3. The oldest checkpoint was 6.040 seconds old. Recovery averaged 26.219 ms and peaked at 35.355 ms. Every one of the 172,800,000 native frames matched the reference. The release clock ran for 3,600,000 ms.

Peak wake delay and peak work can occur in different periods. Both VST3 and native peaked in completion time at block 20,139, while CLAP peaked at block 6,085. None was the first block after a termination. This run meets the zero-miss software criterion. It cannot establish the cause of every previous miss or measure physical device continuity.

The [original hour](validation.md) remains recorded as a timing failure. The retest uses a private release build on the same laptop, with synthetic audio and disposable plugin hosts. The live playback test and queued build have separate executables. The release host in the hour directory has SHA-256 `199e0751009f5c2c26ad97bb31a9bc3de1665d18df344e18c3b68fbfd82f2637`.

## Windows timing investigation

A supervisor waiting for a silent peer could spend a whole Windows clock tick waiting for a short timeout. A [paired measurement](windows-timeouts.txt) used the same event, peer handle and release code for 51 unanswered waits per budget with and without the new timer. These numbers include thread wake-up time.

| Budget | Old median | New median | New maximum |
|---|---:|---:|---:|
| 1 ms | 15.438 ms | 1.101 ms | 1.798 ms |
| 3 ms | 15.560 ms | 3.388 ms | 4.095 ms |
| 10 ms | 15.521 ms | 10.429 ms | 11.077 ms |
| 40 ms | 46.466 ms | 40.367 ms | 41.312 ms |

The [Windows supervisor](../../../plugins/bridge/src/windows.rs) now arms a private, high-resolution timer for positive waits up to 100 ms. The event still wins a simultaneous signal. A zero-time poll stays nonblocking. The original finite wait remains available if creating or arming the timer fails. The supervisor rejects late replies, and the audio callback never waits. A timer can still wake late. No system-wide timer settings changed.

The original test used a five-second reply timeout and counted lateness separately. Timer granularity alone cannot explain the previous 13 late periods, especially the one on the native thread. The original transcript lacks per-block timing. Running the old launcher confirmed that the clock and helpers inherited Idle priority. A separate Idle burst with the corrected VST3 host also completed 60 restarts in one minute without a late block. That makes a simple deterministic restart failure unlikely.

The [repeat launcher](../../../plugins/run_hour.py) puts only its own clock and children at Below Normal, above Idle build jobs and below normal playback. The [clock](../../../plugins/bridge/src/endurance.rs) passes each absolute 40 ms deadline through to the bridge. It records the peak wake delay, peak processing time and worst block separately. A missed plugin reply fails immediately with the lane, block and timing. The five-second limit remains for startup and recovery probes. The clock keeps advancing through recovery. No late period is forgiven.

## VST3 host changes

- A [state stream](../../../plugins/host/src/vst/stream.rs) now accepts a nonempty partial read when the caller supplied a byte-count pointer. The count reports actual progress. An outstanding positive request at EOF fails with a zero count. Fixed-size callers without a count still see a short read fail.
- The [controller handler](../../../plugins/host/src/vst.rs) distinguishes a standalone parameter value refresh from a restart. It reads back changed editor controls when the window closes. Other flags, combined flags and latched restart requests still require reconfiguration. The host checks processor latency after restore, editing and processing.
- The editor fixture requests 16 bytes from an eight-byte state. It sends a 0.25 edit and then changes the controller to 0.375 with only a refresh notification. The desktop test requires 0.375 after close and after a subsequent editor crash and reopen.

## Compatibility and regression results

The [new matrix](supplemental-retest.csv) and [original matrix](supplemental.csv) have the same 86 keys, compared by suite, filename, class ID and binary digest. These are 69 classes and 17 blocked modules from 49 source builds. The [original procedure and fixture caveats](validation.md#compatibility) still apply. Each project trial used new settings. A project match requires identical non-silent audio before and after reopening, and the same PCM hash in all three trials.

| Check | Original | Retest |
|---|---:|---:|
| Consistent project matches | 48 | 60 |
| Stable standalone probes | 14 | 23 |
| Passed both | 13 | 22 |
| Variable standalone probes | 5 | 4 |
| Failed standalone probes | 50 | 42 |
| Blocked modules | 17 | 17 |

All original 48 matches kept exactly the same PCM hashes. All [11 affected VST3 classes](vst3-diagnostic.csv) moved from failed edits to three matching projects. Nine passed the standalone probe as well. 3 Band EQ and 3 Band Splitter still differed when restoring state without replaying overrides. The twelfth additional match, mda Overdrive, remained variable in the standalone probe. mda Tracker moved from variable to failed in that probe and remained inconsistent in project tests. Neither qualifies as stable. These supplemental examples do not complete the [commercial roster](gate.csv).

The Windows release checks passed for all 97 enabled desktop tests, the bridge isolation suite, the short-read and restart-flag regressions, all nine host gain and fault cases, and 24 measured shutdown cycles with 100 instances. A first automation invocation accidentally pointed at the CLAP editor example. Rebuilding the sample-offset example from the pinned source corrected the input and the complete nine-test suite passed unchanged. Strict plugin Clippy passed.

The seven pinned checks correctly classified four stable examples and one each deliberately variable, failing and blocked example. The editor test passed on a private desktop for CLAP and VST3, including the controller-only final value and recovery from the committed state. Stable project reopen and the automated portable-instrument export passed. Unsaved open-editor recovery, commercial compatibility, independent transfer and physical continuity remain separate checks.

## Reproduction

Use the [pinned gain and state fixtures](validation.md#reproduce-the-additional-checks) and the same environment variables. Build outside other runs and keep each transcript in a new file.

```powershell
$PSNativeCommandUseErrorActionPreference = $true
$work = (New-Item -ItemType Directory "target/phase4-$([guid]::NewGuid())").FullName
$env:CARGO_TARGET_DIR = "$work/build"
cargo build --release --locked --manifest-path plugins/Cargo.toml --bin alujo-plugin-host
$env:ALUJO_TEST_HOST = "$work/build/release/alujo-plugin-host.exe"
$artifacts = cargo test --release --locked --manifest-path plugins/Cargo.toml -p alujo-plugin-bridge --lib --no-run --message-format=json | ConvertFrom-Json
$clock = ($artifacts | Where-Object { $_.target.name -eq "alujo_plugin_bridge" -and $_.executable }).executable
& $clock measure_reply_timeout --ignored --nocapture
& $clock crash_smoke --ignored --nocapture
python -B plugins/run_hour.py $clock "$work/hour.txt"
python plugins/check_hour.py "$work/hour.txt"
```
