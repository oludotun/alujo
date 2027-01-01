# Arrangement editing correctness

1 January 2027 | Windows x64 | Production code at `b88e535` | [Diagnostic](../../../desktop/src/audio_edit/audit.rs) | [Observations](arrangement-audit.json)

**Historical findings.** See the [repairs and repeat comparisons](arrangement-fixes.md). The linked test and command now exercise the repaired behaviour.

**P3-10 and P3-11 remain open.** The 12 existing arrangement and audio edit checks passed. All six new curve cases survived journal reopen and one-step undo with the expected project hashes. Neither property guarantees that the edited project sounds right.

## Findings

1. **A razor can change the pitch-shifted recording from the first cut onward.** At both +12 and -12 semitones, 18,000 of 24,000 stereo frames differed. The [event scheduler](../../../crates/kernel/src/engine/events.rs) trims by elapsed output frames, then applies playback speed when advancing the reader. At +12 the first split should resume at source frame 12,000, but the trim advances only 6,000. Preserve the fractional source position and interpolation history across boundaries. Test both directions, non-integer rates, delays, reverse and loop wraps.
2. **Moving a section with its tempo can substitute different source audio.** Swapping bars 2 and 3 changed all 6,000 frames of the relocated fast bar in a continuous take. The reference permutes the original PCM at the original bar boundaries. The slow bar and surrounding material matched. The [split](../../../crates/model/src/model.rs) keeps a tick offset. After the map moves, the scheduler converts that offset using the new tempo history. Preserve the original source-frame anchor for each piece of unwarped audio. Treat intentional musical warp separately.
3. **Ripple operations reshape automation outside the selection.** The [range editor](../../../desktop/src/audio_edit.rs) shifts existing points. A ramp with no interior point leaves the cut clipboard with zero lanes. The [section move builder](../../../desktop/src/edit.rs) already interpolates boundary anchors. Save the curve through the selection and anchor both sides of each join, including the destination of a paste. Verify track and insert lanes independently.
4. **Move to bar 2 can land at bar 3.** Moving the first 4/4 bar past a 3/4 bar with tempo and meter enabled produced bar lengths of 3, 1 and 4 quarters. The [control](../../../desktop/src/controls.rs) calculates the destination against the original map. That takes one beat from the following bar. Its marker moves from quarter 7 to quarter 3. Resolve forward destinations after removing the source, then insert on the requested downbeat. Also test backwards moves, partial bars, section-relative comments and the option to keep the meter fixed.
5. **Duplicate has inconsistent link semantics.** Adding a note to a range duplicate also changed the original. The same happened for an explicit linked copy. Ordinary Playlist Duplicate left the original unchanged. This is a product decision with an editing risk. Prefer an independent range duplicate that preserves links within the copied set, or label the linked behaviour and offer a choice. Use **Make unique** before editing an individual copy.

## Automation results

| Edit | Retained ticks changed | Largest error in dB |
|---|---:|---:|
| Cut or Delete | 11,519 each | 4.0 |
| Insert | 15,359 | 3.6 |
| Duplicate | 15,359 | 2.4 |
| Razor or Move section | 0 each | Below 0.00000001 |

The source ramp goes from -24 to 0 dB. The duplicate starts at -14.4 dB where its source started at -18 dB. The table counts only retained source ticks and excludes newly inserted time and copies. The unselected track stayed unchanged for the range operations.

## Scope and reproduction

Two repeated runs returned identical observations. The PCM fixture uses a non-musical stereo test signal at 48 kHz, four short 1/16 bars, 120 BPM and an optional step to 60 BPM at bar 3. Razor cuts are at the start of bars 2 and 4. Plain, reverse with fades, delay, polarity and gain line, an existing equal-power overlap, and a tempo step all split exactly at unity speed. A constant-tempo section permutation also matched exactly. The curve probe edits bar 2 and evaluates every retained tick using the desktop interpolator.

The probes invoke edit builders, project operations, the store and the offline renderer. They do not exercise pointer gestures, device playback or every effect. Two further risks warrant UI fixtures. Group expansion in the [time editor](../../../desktop/src/audio_edit.rs) follows only one hop, and Crossfade overlap accepts a fully nested clip even though the outer fade ends at its own later edge. Neither was counted as a reproduced failure.

```powershell
cargo test --locked --manifest-path desktop/Cargo.toml --target-dir target/arrangement-check --bin alujo-desktop -- --exact audio_edit::audit::arrangement --nocapture --test-threads=1
```

Inspect the emitted `ARRANGEMENT` JSON. The regression assertions now require exact samples and correct placements, linkage and curve values. This audit used an isolated test binary linked to cached dependencies on one below-normal-priority CPU.
