# Phase 1 headless studio results

**2 January 2027.** [Mix and export fixes](mix-export-fixes.md) cover all five [audit findings](mix-export-audit.md). Selected exports now have separate delivery folders. Older export folders may still contain excluded recordings. Check the returned file list before sharing.

**1 January 2027.** [Recovery fixes and verification](../phase1/recovery-fixes.md) cover the five faults in the [original audit](../phase1/recovery-audit.md). Preserve an untouched copy before investigating a suspect project.

30 December 2026 · [Specification](../../spec/phase-01.md) · [Implementation](https://github.com/oludotun/alujo/commit/a9aaa2b) · [Four-platform CI](https://github.com/oludotun/alujo/actions/runs/52730688781)

**The [follow-up trials](arrangements.md) also passed 10/10** with linked phrases, insert effects, moving automation, return sends and master processing. See [edit timings](edit-speed.md), [offline throughput](render-speed.md), [native codecs](codecs.md) and [shared live playback](arrangements.md#playback-and-other-checks). The original results below describe the earlier build and its 55 operations. The updated catalogue includes `pattern.place` as operation 56.

**The original song gate passed 10/10.** The threshold was nine. P1-06 still needs the official EBU test files. Both earlier P1-19 loader builds completed a full day on 31 December. Three people have yet to give listening feedback for Phase 5. Listening is outside the numerical pass mark. The [ZBook is the current development test machine](../phase0/zbook.md). Pending prototype checks and the later reference comparison do not block Phase 2.

## What the two models made

Each model worked on all five briefs. A used GPT-6.3-astra and B used GPT-6.2-astra. Each started with an empty Windows project at 44.1 kHz with seed equal to the brief number. The agents used a [stdio client](../../../tools/gate_client.py) to send MCP requests. They could inspect tool responses, retry and write their own arrangements. No person edited the songs. These were two model sessions with five projects apiece. The per-run figures include retries.

| Brief | Target LUFS | A seconds / tracks / sections | A LUFS | B seconds / tracks / sections | B LUFS |
| --- | ---: | --- | ---: | --- | ---: |
| 1. Sunlit synth-pop at 120 BPM with bass, keys and a contrasting chorus | −16 | 120 / 7 / 6 | −16.03 | 120 / 6 / 3 | −16.00 |
| 2. Night-time downtempo at 96 BPM with warm pads and sparse broken drums | −18 | 120 / 7 / 5 | −18.00 | 120 / 6 / 3 | −18.00 |
| 3. Dance at 128 BPM with a stripped break and energetic return | −14 | 120 / 7 / 6 | −14.25 | 120 / 6 / 3 | −14.00 |
| 4. Plucked chamber groove at 100 BPM with a melodic answer and contrasting middle | −17 | 120 / 7 / 5 | −17.00 | 115.2 / 6 / 3 | −17.00 |
| 5. Spacious electronic waltz at 108 BPM in 3/4 with a bell motif and swelling finale | −19 | 120 / 7 / 5 | −19.00 | 120 / 6 / 3 | −19.00 |

All ten 24-bit masters had zero clipped frames and measured peaks below −1 dBTP. The largest loudness error was 0.248 LU. Brief A3 passed the 1 LU song tolerance but missed the stricter 0.2 LU normalization target. The normalization loop reports a miss when the peak and gain constraints prevent reaching the goal.

The [checker](../../../tools/verify_trials.py) independently reads the integer samples of each instrument stem. It requires a peak above −80 dBFS to count the track. It checks section positions, duration, the engine's loudness and peak measurements and the replayed project and master hashes. Its structural checks cannot judge how convincing a chorus or break sounds.

For each project, an Ubuntu 26.04 x86-64 container on the same Windows host received the journal, exported WAVs and receipt. Docker networking was disabled. The Linux executable rebuilt the snapshot from the journal and verified **10 masters and 65 stems** against fresh renders. This used a separate OS environment on the development computer. The final build repeated the checks, and reapplying the accepted input batches to new Windows projects reproduced each intermediate project hash.

See [full results and PCM hashes](trials.json) and [tool calls and token counts](payloads.csv). The [token counter](../../../tools/count_trial_tokens.mjs) uses o200k_base over compact request and result payloads. It excludes protocol framing, private reasoning and prompts. Some requests cost tens of thousands of tokens because the agents sent expanded note arrays. Future trials should compare compact pattern notation. The original audio, projects and private call logs remain local.

## Task evidence

| Task | Result and scope |
| --- | --- |
| P1-01, P1-02 | [Release tests](../../../crates/studio/tests/project.rs) check 100,000 seeded multi-operation sequences. They serialize and reload each edited model, apply the diff, reverse every change and compare the initial hash. All runners check one pinned aggregate of the intermediate project hashes. Separate journal tests cover dry runs, rejected batches, disjoint rebases, named conflicts, undo and redo. |
| P1-03 | All 55 operations share [the catalogue](../../spec/phase-01-ops.md). Tests check the manual, derived payload fields, generators, help, and example applications. PowerShell Test-Json independently accepted all 55 schema examples. |
| P1-04 | [1,000 forced Windows process terminations](../../../tools/check_recovery.py) during or after submission of a second edit recovered at least the first acknowledged edit every time. On the published build 296 recovered revision 1 and 704 recovered revision 2. [Linux CI](https://github.com/oludotun/alujo/actions/runs/52730688781/job/163199178553) retained every acknowledged edit in another 1,000 runs, including all 433 where both edits were acknowledged. A separate test injects a torn line, damaged snapshot and altered committed record. This exercise covers process failures. Power-loss recovery requires a separate test. |
| P1-05 | [Text round trips](../../../crates/formats/src/formats/notes.rs) cover all key names, ties, chords, rests, dots and tuplets, with bar-specific errors and JSON fallback. |
| P1-06 | **Open for the official files.** [Audio report](audio.md) covers FFT, resampling, interpolation and 19 synthetic integrated loudness comparisons with ebur128. The EBU archive returned HTTP 403. The report also records a loudness-range discrepancy on a short stress signal. |
| P1-07, P1-08 | [Graph tests](../../../crates/kernel/src/engine/tests.rs) check 50 compensated impulse routes, buffer reuse, insert state transfer, ramp and loop timing, automation, quick seeking and bit identity at 1, 2, 8 and 24 workers. |
| P1-09 | A static oscillator sweep through C7 measured worst non-harmonic energy of −96.661 dB. The 40 preset single-note loudness span was 3.396 LU. This excludes modulation and arbitrary user patches. |
| P1-10, P1-11 | [Synthetic SFZ and SF2 fixtures](../../spec/phase-01-formats.md) exercise key and velocity boundaries, sample playback, loop and round-robin behaviour. Choke, pad buses and layered voices are tested. All five original algorithmic drum kits have pinned PCM digests. |
| P1-12 | Seven frequencies from 125 Hz through 14 kHz produced maximum EQ and filter response error of 0.00000013 dB. The hard-knee compressor curve stayed within 0.2 dB from −42 to 0 dB. See [the full-chain test](../../../crates/kernel/src/engine/tests.rs) for all nine effects. |
| P1-13, P1-14 | [Codec and analysis tests](audio.md) include independent 24-bit PCM decoding, a normalization fixture within 0.2 LU, and planted clipping, masking and polarity problems. A separate note test locates a wrong key by clip and tick. MIDI fixtures cover SMF 0 and 1. |
| P1-15 | All four targets passed. The [macOS ARM64 runner](https://github.com/oludotun/alujo/actions/runs/52730688781/job/163199178688) regenerated the 44.1 kHz study and verified all 21 files against the [original Windows receipt](../../../tests/golden/phase1/windows.json), including the journal chain, settings, measurements and project hash. A corrupted stem fails verification locally. |
| P1-16 | [MCP report](mcp.md) records seven checks across three applicable official scenarios, direct SDK coverage of all eight tools and 16 error paths, and a 639-token 30-track overview. |
| P1-17, P1-18 | [Generated song checks](generated.md) cover 10,000 library items with 2.599 ms worst local lookup and 1,000 three-bar songs at each of 48 kHz and 8 kHz. Independent checks include form, timing, harmony, track gains and sample sums. Linux x64 CI reproduced the Windows aggregate PCM digest at 48 kHz. |
| P1-19 | **Completed on two earlier builds.** The final `cases/progress.txt` records under `target/phase1-soak-20261230` and `target/phase1-soak-a9aaa2b` show 2,715,303,936 and 2,538,041,344 cases respectively in 86,400 seconds each. Both reached `complete` with empty stderr on 31 December. Separate exit codes were not retained. The second run included AIFF, RF64 and MIDI seeds from the study. Later native codec additions have only [short-run evidence](arrangements.md). |

## Reproduce

Use the [root commands](../../../README.md) first. From the repository root the following commands exercise the public fixtures. The Windows run included 65 passing tests with the two optional FFmpeg tests enabled.

```sh
cargo test --locked --workspace --release
cargo run --locked --release -p alujo-studio --example validate_songs
python tools/check_recovery.py target/release/alujo 1000
cargo run --locked --release --manifest-path tests/audio-reference/Cargo.toml
cargo run --locked --release -p alujo-studio --example fuzz_loaders -- 86400 target/soak
```

Use `target/release/alujo.exe` on Windows. The loader run requires a fresh output directory. It mutates inputs for native WAV, RF64, AIFF, MIDI, SF2, SFZ, note, JSON model and operation parsers, records progress every minute and saves a reproducer on a caught panic. Check the final `complete` line, elapsed time and exit code. CI runs a 15-second smoke check. It cannot close the 24-hour requirement.

Repeat the song experiment with new projects named `Trial-a1` through `Trial-b5` under `target/trials` and a copy of the release executable in that folder. Use the [MCP instructions](mcp.md) and the five briefs above, with a different model for each letter. Preserve the resulting calls, snapshots, journals and WAVs. On Windows with NumPy, Docker Desktop, the Ubuntu image and the Rust musl target installed, run the following to check those local trials.

```powershell
$env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = 'rust-lld'
cargo build --locked --release --target x86_64-unknown-linux-musl --bin alujo
python tools/verify_trials.py
node tools/count_trial_tokens.mjs
```

Only use the trial client in a fresh directory for each independent experiment. It appends requests and responses to the separate `calls.jsonl` file used for counting calls.
