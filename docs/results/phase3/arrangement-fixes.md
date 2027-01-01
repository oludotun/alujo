# Arrangement editing repairs

1 January 2027 | Windows x64 | Local changes based on `b88e535` | [Initial audit](arrangement-audit.md) | [Repeat results](arrangement-fixes.json)

The five audit cases now pass in the [offline regression suite](../../../desktop/src/audio_edit/audit.rs). Two runs produced identical reports. Phase 3 acceptance remains open. These results cover the edited source and disposable projects. The endurance queue uses separate pinned builds.

| Case | Before | After |
|---|---|---|
| Razor at +12 and -12 semitones | 18,000 differing stereo frames in each 24,000-frame comparison | Zero in both |
| Swap two bars carrying a tempo step | 6,000 differing frames out of 36,000 | Zero, including a second split of the moved piece |
| Cut, delete, insert and duplicate through a gain ramp | Up to 4 dB change outside the edit, cut lost the lane | No retained tick exceeded 0.00000001 dB error. Cut retained the curve and the duplicate started at -18 dB |
| Move a 4/4 bar past a 3/4 bar | Requested bar 2 landed at bar 3, creating a one-beat bar | Bar 2 with lengths of 3, 4 and 3 quarters. The following marker stayed at quarter 7 |
| Edit the copy after range duplication | Original received the new note | Original unchanged. Deliberately linked copies still share edits |

## Editing rules

- The [sample scheduler](../../../crates/kernel/src/engine/events.rs) computes position from elapsed frames and playback rate with the original interpolation window. [Waveform windows](../../../desktop/src/timeline.rs) account for rate and placement delay. The thirteen comparisons include a reverse fractional-speed take, a delayed loop, a stationary trimmed take beside a tempo edit, a gain envelope with fades and a frame-locked warp.
- [Relocated audio](../../../crates/ops/src/ops/arrangement.rs) can store an optional `elapsed_frames` trim anchor. Unwarped takes keep their original position when the destination tempo differs. Tick-anchored warp still follows the musical map. Explicit offset and loop edits clear stale positions. The optional `envelope_frames` field preserves fade and gain coordinates across tempo moves.
- [Time edits](../../../desktop/src/audio_edit.rs) interpolate at half-open boundaries. Pasting replaces automation inside the destination range. Non-ripple duplicate leaves the outside curve intact. Insert lanes and off-selection tracks have separate controls. The six journal cases preserved the edited hash after reopening and restored the original hash after one undo.
- With **Move tempo and meter** selected, a forward section move resolves the requested bar against the grid after removing the source. With the option disabled it uses the original grid.
- Each distinct content source gets one independent copy per range duplication. This preserves intentional links within the copy. Backing WAVs remain shared and immutable.

## Independent review

Review found that moving tempo could change the sound of a neighbouring take even when its start tick stayed put. It also identified stale trim positions and envelope timing across splits. The additional audio comparisons above exercise these cases. The [operation tests](../../../crates/ops/src/ops/arrangement.rs) check nested section comments and confirm that duplicating on a uniform grid avoids extra tempo and meter entries that would prevent later composition.

The automation checks use compiled playback curves. In the constant-tempo fixture they compare the same local sample for every retained tick in each 6,000-frame bar. Rounding absolute half-frame ties separately can select neighbouring samples. A second fixture at 30,720 Hz has exactly one or two frames per tick across a 120 to 60 BPM step. It checks every retained and copied bar after move, duplicate and delete.

## Compatibility and scope

Old projects omit both optional frame fields. Earlier readers that reject unknown fields may fail to open projects saved with either field. Keep an original backup and use the updated reader for edited projects. Existing transposed trims may sound different because playback now applies pitch speed to the elapsed trim. Previously discarded automation and already edited linked content cannot be reconstructed from the current state alone.

The regression tests do not certify every tempo ramp, crossfade gesture, partial-bar interaction or live device. The two additional UI risks in the original audit remain outside these five cases. No device or plugin was opened.

```powershell
cargo test --locked --manifest-path desktop/Cargo.toml --target-dir target/arrangement-check --bin alujo-desktop -- audio_edit::audit:: --nocapture --test-threads=1
```

See also the [assistant workflow checks](../phase5/workflow-fixes.md) for whole-section proposals.
