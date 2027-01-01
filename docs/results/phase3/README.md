# Phase 3 recording and audio editing

**1 January 2027.** [Recovery fixes and verification](../phase1/recovery-fixes.md) cover the five faults in the [original audit](../phase1/recovery-audit.md). Preserve an untouched copy before investigating a suspect project.

31 December 2026 · Windows development preview · [Usage](../../../desktop/README.md#record-standalone-audio-phase-3-preview) · [Acceptance plan](../../spec/phase-03.md) · [Capture architecture](../../decisions/0007-standalone-inputs.md)

See the [cross-phase review and retest](../phase2/independent-review.md).

**Deferred pending hardware.** Run the [16-input endurance and three-interface loopback checks](../../spec/phase-03.md#gate-procedure) as the respective interfaces and cables become available. Measure P3-14 MIDI jitter against a physical timing reference when connected. Keep these results separate from synthetic capture and continue development under the [project plan](../../02-implementation-plan.md#7-phases).

**Acceptance remains open.** The software checks below used synthetic input and disposable projects. No new physical input, cable loopback or musician trial was performed. The [Phase 2 playback trials](../phase2/README.md) are separate.

## What can be tried

| Tasks | Implemented | Limits and remaining checks |
| --- | --- | --- |
| P3-01, P3-02 | Local input scan including opt-in Windows ASIO, 1–32 mono routes, common ten-second queue, free-space checks, RF64 checkpoints, session review, archive and multi-track commit with undo | Independent input clock. Verify device changes, slow storage, disk exhaustion and real driver callbacks. |
| P3-03, P3-04 | Opt-in duplex sweep on shared default output, imported return WAV, saved delay profile, estimated callback alignment and signed offset. Off, Auto and Always monitoring with optional low-latency destination inserts | Measure three interfaces and check overdub placement and drift. Automated calibration needs matching shared output, rate and period. The 64-frame monitor budget is a software limit. |
| P3-05 | WAV/RF64 range reader, multiresolution waveform peaks, asynchronous playback and sampler paging. Misses fade over 32 frames and increment the disk counter. Offline reads wait and verify. | Test sustained cold reads on a known SATA SSD. The processed clip reader follows edits, trims, envelopes and warp. Warped sources use memory. Processed waveform thumbnails are skipped above 268,435,456 frames. |
| P3-06, P3-07 | Beats, Tones, Signalsmith Full and Resample, pitch and formants, tick or frame markers, tempo estimates and browser preview | [Reference comparison](signalsmith.md) and Windows/Linux x64 checks completed. ARM64, blind listening and pitched impulse review remain open. |
| P3-08, P3-09 | Punch buttons and F2 marks, retained pre-roll, transport-aligned loop splitting, grouped take swipes, equal-power fades and single-swipe undo | Marks use the latest reported playhead and complete input callback. Passes are divided on placement. Verify physical timing, drift and audible transitions. |
| P3-10, P3-11 | Fades, gain line, polarity, reverse, crossfade, razor, cut/paste with automation, delete, insert and duplicate with track scope and linked groups | [Arrangement fixes](arrangement-fixes.md) passed offline comparisons for pitch, tempo, automation, mixed meters and duplicate isolation. Interaction trials remain. |
| P3-12, P3-13 | Versioned spectral-flux onset cache keyed by PCM digest, source tempo, clip and pad slices, marker quantisation, groove notes, strip silence, peak and LUFS gain, batch names, fades and gain | Source analysis covers the underlying asset. A labelled real drum dataset is still needed for the F-score. |
| P3-14, P3-15 | MIDI overdub, range replacement, step input, retrospective MIDI with tempo suggestions and rolling audio capture | Buffering starts explicitly. Audio is capped at 300 seconds and 1 GiB. MIDI is capped at 1,800 seconds and one million messages. Measure jitter against hardware. |
| P3-16 | Collect, compact and template copies, digest-checked relink, verification on save | [Portability fixes](portability-fixes.md) passed the offline restore drill. Compact preserves current prints and templates omit them. Copies start fresh histories and exclude raw takes. Second-machine transfer remains open. |
| P3-17, P3-18 | Repeatable paced recorder, editor and writer-interruption harness. The full simulated test passed on 31 December. | Physical input and loopback remain open. Three performer sessions and at least six interfaces still required. |

## Recording and recovery

The writer stores one float32 mono RF64 file per selected input under `recording/take-…/`. It requests checkpoints every 200 ms and checks a two-minute disk reserve before opening files and at checkpoints. Scheduling and storage delays can extend the interval. The writer stops on a fault. It does not resume beyond a gap.

- `session.json` identifies the device, channels, sample rate and local clock. `writer.lock` excludes concurrent recovery while recording.
- `timing.json` stores the observed input period, estimated input latency, routes, available playback alignment and any punch marks at finalization. `result.json` records the common frame count and early-stop reason.
- Version 2 stores BLAKE3 checksums of each input's PCM in `checkpoint.json` and the final `result.json`. The writer publishes each manifest after syncing all inputs. Placement checks the applicable digests. A mismatch blocks the edit.
- In **Takes and recovery**, review the listed inputs, warnings and placement before confirming salvage. A missing input leaves its original number unused. If timing is missing or damaged, set start and latency manually. Legacy takes and audio beyond the last verifiable boundary require explicit review.
- Normal imports follow the last published RF64 lengths. Recovery reads the common complete physical prefix from recognized session files, including when a header update was interrupted. It leaves the originals intact. An interrupted or stopped capture records the first unavailable source frame and marks the timeline if it lies within the placed range. A timing warning alone creates no dropout marker.
- The engine validates the base revision and take ID. It stages chunks of up to 4,194,304 frames, then journals a single `record.commit`. Placement uses the start tick converted to samples, minus latency, plus the signed offset. The remaining sub-tick delay is preserved. Long imports can block other engine requests while staging.

## Local checks

The workspace suite passed 106 tests. The desktop all-targets suite passed 85. A separate onset scoring test covered one-to-one matching at the time tolerance. Three additional FFmpeg comparisons, the paced file test and the forced termination test ran separately. The two GPU tests were left out during the ongoing playback trial. The ASIO build and the UI check used an isolated target directory. The UI check opens all three new dialogs, reverses an imported synthetic clip, selects Signalsmith Full and applies tick markers through the editor. Undo restores the project hash after each edit. The test does not start input.

| Fixture | Observed result |
| --- | --- |
| Variable callbacks at 32 × 48 kHz and 8 × 192 kHz | One second per configuration. All 1,536,000 samples matched in each run. No measured allocations during queue pushes. |
| 200 forced terminations | Each disposable writer was killed after a checkpoint and a random 0–9,599 additional input frames. All 9,600 checkpointed frames on both channels matched. The test covers that interval and excludes physical power loss. |
| Torn session through the shared engine | Two clients saw the same two clips with 9,600 frames each despite different header lengths and an incomplete final sample. One undo and reopen restored the original project hash. |
| Calibration and monitoring | An inverted synthetic return recovered the exact 327-frame delay after 12,000 warm-up frames. The transport fixture started 10 ms before a callback and recovered the expected sub-tick and loop offsets. Silence was rejected. The monitor fixture bypassed a limiter, admitted a 48-frame insert and reserved 16 frames for queued audio. Dry samples were unchanged. |
| 200 distinct stereo files | Local paced release test compared 28,800,000 stereo frames with the generator in 3.0001 s, with zero misses. Preparation reads the files for verification, so the OS cache may be warm. |
| Stretch | Live and offline PCM matched on Windows x64 and Linux x64 (musl in a local container). Both passed the pinned hash `cc0f2929f9d0213ad7a8fba3e3395c5dd7ac3bd7ac929221b9bc11e52c5f433c`. All four modes placed synthetic opposite-polarity attacks within 1 ms at 48 kHz. |
| Editing | Twenty loop passes on two inputs aligned. Five grouped take choices on two tracks undid exactly. A split with fades, delay, polarity and gain automation matched the unsplit render. Eighty randomized range edits and a 1,000-clip batch passed undo checks. |
| Tempo | All ten synthetic impulse phrases returned the intended BPM in the top three and matched the annotated onsets. |
| Portability | The collected project reopened and verified all assets after relocation with the original project renamed and input WAV removed. Compact and template copies retained the expected media. A wrong relink was rejected. |

## Reproduce

Run from the repository root. Use a separate build directory during other trials.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target/phase3-build'
cargo test --locked --workspace
cargo test --locked --manifest-path desktop/Cargo.toml --all-targets
cargo test --locked -p alujo-analysis -- --ignored
cargo test --locked --release -p alujo-kernel --features project paced_200_files -- --ignored --nocapture
cargo test --locked --manifest-path desktop/Cargo.toml --lib kill_recovery_200 -- --ignored
```

The [Signalsmith report](signalsmith.md) covers reference builds, spectral measurements and randomized listening trials. To evaluate drum recordings, put a text file next to each WAV with the same stem and a `.txt` extension. Supply unique increasing onset times in seconds separated by whitespace. Run `cargo run --locked --release -p alujo-analysis --example score_onsets -- kit1.wav kit2.wav`. Each detection can match one annotation within 25 ms. The command pools counts across recordings and exits unsuccessfully below F1 of 0.90. A smoke run matched 10 of 10 synthetic impulses with no extra detections. The labelled performance gate remains open.

The following test requires a new directory. For a seven-second smoke run, first set `$env:ALUJO_PHASE3_SMOKE = '1'`. For the full test leave that variable unset. The harness runs 16 channels at 48 kHz for one hour, followed by one channel at 48 kHz for eleven hours. It rotates temporary takes, checks each decoded sample before removing that fixture, edits a separate journal and interrupts isolated writer children throughout the run. The full run writes about 19 GB cumulatively. It does not retain twelve hours of audio.

```powershell
$env:ALUJO_PHASE3_SOAK = Join-Path $PWD ("target/recording-" + [guid]::NewGuid())
cargo test --locked --manifest-path desktop/Cargo.toml --lib recording::tests::endurance -- --exact --ignored --nocapture
Get-Content (Join-Path $env:ALUJO_PHASE3_SOAK 'progress.jsonl') -Tail 2
```

The progress counters restart for each channel configuration. Claim completion only after a successful process exit and a final record with `final=true` and `smoke=false`. The isolated run `20261231-090434` finished on 31 December. Its Rust test runner reported one pass in 43,202.15 s. The final record has `final=true`, `smoke=false` and revision 900. The 16-channel segment verified 172,800,000 frames with 240 edits and 24 interruptions. The single-channel segment verified 1,900,800,000 frames with 660 edits and 66 interruptions. This was simulated capture on a binary predating the later monitor, punch, Signalsmith and alignment changes.
