# Phases 2 and 3 · implementation review and retest

31 December 2026 · Windows x64 · HP ZBook Fury 16 G9 · baseline `b3b95b7` plus the changes documented here

**Decision.** The optimized preview is ready for supervised trials with copies of projects. Both phases still have open acceptance checks. The [Phase 4 plugin isolation prerequisite](../phase4/README.md) passed separately.

I compared the [Phase 2](../../spec/phase-02.md) and [Phase 3](../../spec/phase-03.md) task lists with source, previous results and fresh release tests. I traced failure paths and added targeted regressions. This was a fresh code and test review by the implementing agent. There was no external reviewer, listening panel or physical input trial. The long playback and recording runs and the queued latency build kept their original binaries. Their results cannot qualify these changes.

## Findings and repairs

| Risk | Failure and change | Evidence |
|---|---|---|
| High · playback | A second rapid edit could expose the original mix again while the replacement was incomplete. The callback now checks a publication sequence and keeps the previous replacement available while the next one renders. The [feeder](../../../desktop/src/live.rs) defers a third edit until the current refill and callback read finish. Starvation also invalidates the outdated playback clock. | [Queue tests](../../../desktop/src/live/output.rs) cover a second refill finishing during a callback, stale tickets, a partial refill, generation changes and starvation. The callback source audit now covers event-driven shared output. |
| High · MIDI | Replacing a range from an overflowing capture could delete notes using incomplete data. Closing the port now precedes the final overflow check. Replacement is blocked until the user discards the partial take or chooses overdub. | [Overflow regression](../../../desktop/src/piano/midi.rs) checks preservation of the captured notes and refusal to replace. |
| High · grouped takes | A shorter microphone take could silence an existing comp outside its usable interval. A swipe now applies only to the contiguous interval shared by all participating tracks. | [Grouped comp test](../../../desktop/src/audio_edit.rs) checks unequal lengths and retained material. |
| High · punch | Input marks followed disk progress. A busy writer could put a punch earlier in the source. Marks now follow the last complete callback accepted into the input queue. | [Recorder tests](../../../desktop/src/recording/tests.rs) hold off draining and check the accepted prefix on overflow. |
| High · placement | Wall-clock adjustments and later changes in callback delay could shift the start. Recording uses a common monotonic time base across processes and the first callback's delay. Missing anchors and out-of-range timing metadata are rejected or ignored. | Clock and placement tests include signed offsets at four rates, missing anchors and extreme metadata. Physical input and output device clocks can still drift. |
| Medium · slicing | Trimming before slicing could consume source samples before accounting for sub-tick delay. Slices now follow renderer timing, rebase gain points and reset inherited fade trim. | [Slice test](../../../desktop/src/audio_edit.rs) checks trims on both sides of the delay boundary. |
| Medium · diagnostics | The playback endurance report omitted shared event mode and disk misses. New runs record those fields and the requested frame size, and fail on disk dropouts. | [Soak harness](../../../desktop/examples/soak.rs) compiled in the release suite. The queued executable was left unchanged. |

## Coverage against the plans

The table identifies the evidence sampled for each group. Earlier results and the full list of remaining requirements are in the [desktop results](README.md) and [recording results](../phase3/README.md).

| Tasks | Checks reviewed or repeated | Remaining work |
|---|---|---|
| P2-01–03 | Replica drift, one million batches, reconnect, loop seams, count-in, meter and live output tests | Physical device loss, 128-frame stability and endurance on the reviewed build |
| P2-04–10 | Keyboard commands, control names, Inspector persistence, arrangement, linked clips, waveform offsets and section undo | Mixed-DPI displays, blind users and broader interaction coverage |
| P2-11–14 | GPU timing and geometry reuse, note editing, expression, scales and deterministic groove | Timed producer input and hardware MPE |
| P2-15–19 | Mixer, meter, automation thinning, preset parameters, library worker, pitch and tempo matching | Reference loudness files, listening and sustained large-library playback |
| P2-20–23 | Journal, version history, recovery, diagnostics and release startup | Clean installs on target systems and eight producer sessions |
| P3-01–04 | Simulated 32 inputs at 48 kHz and eight at 192 kHz, writer recovery, alignment, monitor budget and dry files | Cable tests within one sample on three interfaces, round trip, drift, disconnection and disk exhaustion |
| P3-05–07 | Paced reader, decoder comparisons, stretch reference, tempo and warp cases | Cold SATA, target parity, pitched transients and blind listening |
| P3-08–11 | Loop placement, grouped swipes, gain and fades, cut and paste with automation, randomized ranges and undo | Live loop passes, listening for clicks, more complex tempo and overlap cases |
| P3-12–16 | Slice timing, 1,000 clips in one undo, MIDI overflow and retrospective capture, project copying and relinking | Labelled drums, phrase set, hardware jitter and transfer to a second computer |
| P3-17–18 | Separate short smoke test and 200 forced writer exits | Final overnight evidence, three performer sessions and at least six interfaces |

## Fresh measurements

The workspace release suite passed 108 tests and all four opt-in tests. The 200-file reader processed 28,800,000 stereo frames in 3.001 seconds with zero missing frames. The desktop release with ASIO and real-time auditing passed 99 default tests. Both desktop and host lab passed Clippy with warnings denied. Three host lab tests passed.

Two separate desktop checks each forced 200 disposable recording writers to exit. All 400 recovered within the 250 ms budget using synthetic tails after a checkpoint. This exercises writer recovery, not whole-machine power loss. The seven-second smoke run used a separate directory. The GPU geometry check passed. A separate 50-track feeder test delayed rendering three times each by 20 and 38 ms across 562 callbacks in the final run with zero missing frames or underruns. These results do not identify the cause of the two earlier [dropout incidents](../../../desktop/AUDIO.md#shared-playback-investigation-on-the-zbook-31-december-2026).

### Shared playback edit response

Muted Windows event-driven shared output at 48 kHz delivered 480-frame callbacks. The [66 individual measurements](review-edits.csv) cover gain, mute and note changes on 8 and 50 tracks. Times run from engine request receipt to the estimated device presentation of the first changed packet. They exclude pointer processing and acoustic output.

| Playback | Below 50 ms | Median | p95 | Maximum |
|---|---:|---:|---:|---:|
| Regular edits | 48/48 | 30.303 ms | 40.522 ms | 42.482 ms |
| Three seconds idle before each edit, 3,072-frame target | 12/12 | 31.111 ms | 39.412 ms | 39.412 ms |
| 5.2 seconds idle before each edit, 3,072-frame target | 6/6 | 33.927 ms | 38.928 ms | 38.928 ms |

All three sets had zero dropouts, missing frames, missed callbacks, render overruns, driver errors and reported audio-thread allocations. One journal acknowledgement took 68.894 ms on an 8-track gain edit. The audio estimate for that edit was 27.898 ms. The [journal round trip](edit-latency.md) overlaps playback. The longer idle run used the same engine just before the final renderer rebuild. Exclusive mode and 128-frame acceptance remain open.

### Reproduction

Run the [desktop checks](../../../desktop/README.md#development-checks) in release mode with `asio,rt-audit` and follow the [latency procedure](edit-latency.md) on copies. For recovery, use the opt-in desktop library tests with `ALUJO_PHASE3_SMOKE=1` and `ALUJO_PHASE3_SOAK` pointing to a fresh, nonexistent directory. Use one test thread. The [piano test](piano.md) runs separately with `ALUJO_PIANO_SCROLL=1`. Use only shared output on a machine with other active audio.

| Windows 0.2.2 binary | SHA-256 |
|---|---|
| Final release with ASIO and real-time audit | `5a2b7287e87bb2b476546cd4c59d6b7eeb0db19b64dab2cf39d9f166385a493a` |
| Reviewed preview with ASIO, no audit | `2f925cf8f38c5584c7138b84c6daa91ba897716023c09f73fbbf2e5a556a7899` |

### Editor and stretch

The separate optimized preview reported ASIO enabled and real-time audit disabled. Windows UI automation found no unnamed controls across nine views. It exercised note entry, linking, track order, deletion, export dialog, automation, recorder panels, synthetic audio import, reverse, Signalsmith Full with tick markers and undo.

All eight standard [Signalsmith comparisons](../phase3/signalsmith.md) stayed below 0.01 relative spectral error, worst 0.001069. On synthetic impulses at 110% duration and +300 cents, errors were 0.036246 and 0.035605. Time-only cases rounded to zero. The pitched transient difference remains unresolved. Repeat with representative drums and blind listeners before claiming parity.

### Piano roll timing

The [five-minute 10,000-note scrolling test](piano.md#independent-review-on-the-zbook-31-december-2026) missed the 8 ms p99 budget at 10.061 ms. After reusing matching texture rows, the unchanged test passed at 7.459 ms p99 across 18,000 frames. The captured image matched byte for byte. The worst frame took 16.700 ms. A shorter trial during compilation and recovery tests still missed at 9.791 ms p99. Repeat under controlled load and on the reference laptop.
