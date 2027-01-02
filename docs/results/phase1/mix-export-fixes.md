# Selected export repairs

2 January 2027 | Windows x64 | Local changes based on `4291656` | [Original audit](mix-export-audit.md) | [Repeat measurements](mix-export-fixes.json)

**Use the file paths returned by the export.** For project-managed exports with a track list, the master and requested stems now share a selection-specific folder inside `exports/`. A previous full export may still contain private material. Share only the listed deliverables and matching sidecars. No old files are removed. The project folder and receipt are separate from the audio delivery.

| Check | Audited behaviour | Updated result |
|---|---|---|
| A selected, B excluded | Five files verified, including dry B at peak 0.5 | Three verified audio files, all decoded equal to A. No B stem or sidecar in the selected delivery. The previous full export's dry B stayed byte-identical. |
| Return only | 0.25 instead of solo's 0.125 | 0.125 for selected, through-master, solo and post-fader. A nested return also matched exact and quick range controls with a solo-safe sibling and a clip on the downstream bus. |
| Sidechain | 0.125 after losing detector B | 0.026466 at frame 5,000 for selected A, through-master A, solo A and full post-fader A. Full buffers matched. Detector B is disclosed in the master and absent from dry A. |
| Delay tail | Verified audio with no source listed | All 4,500 frames matched the full-render slice. The 0.03125 peak is unchanged. The receipt identifies `clp_a`. A master delay also carries attribution into through-master output. |
| Frozen plugin | A valid print returned `E_IN_USE` during track selection | The selected print and through-master stems match the expected samples. A stale print and a combined group print requested as one component are rejected. |

## How the changes work

The [renderer](../../../crates/kernel/src/engine/graph.rs) only allocates export buffers for requested tracks. The [routing masks](../../../crates/kernel/src/engine/graph/mix.rs) preserve detector and send feeds while removing parallel audio paths. Through-master rendering intersects the stem with the original selection. Local clips on a downstream bus do not enter merely because the selected track passes through it.

The saved project remains unchanged. Selection leaves the original freeze key intact. The renderer tracks cuts to inputs through the graph. A print dependent on a cut path cannot substitute for a newly isolated signal. Where a native insert can be recomputed, it runs again. An unavailable plugin without a usable print fails closed.

[Disclosures](../../../crates/ops/src/provenance.rs) trace the delivery tap. Dry captures precede the strip's own mute and effects. Active processors can carry sound from earlier clips, so range attribution conservatively includes prior material on affected paths. The export keeps its exact time boundaries. This can list contributors whose tails have decayed. Project length still determines where the render stops.

## Independent review

The follow-up checks cover five more cases.

- An unexpected dry stem in a reused selection directory stops both export and verification. The file remains unchanged.
- A return exported alone has zero stem-sum error. The calculation includes the delivered return. Selecting both a bus and its children can still double-count audio.
- A sampler note ending at the start of the range leaves a 0.094144 peak on both the direct and alternate region-bus trials. Both dry disclosures retain the source clip, including when transposition reaches the highest MIDI key.
- A valid frozen group remains usable when its excluded input was already muted.
- The CLI rejects track and range filters for whole-project MIDI export before writing any file.

## Verification and limits

The [offline regression](../../../crates/studio/tests/mix_export.rs) produced identical measurements twice. It uses disposable 48 kHz projects, synthetic stereo signals and a synthetic identity print. Thirteen related checks passed covering engine routing, printing, studio workflows, provenance, replay and tamper detection. The CLI filter check also passed. Local verification used isolated executables linked to cached dependencies on a single below-normal-priority CPU. No physical device, third-party plugin process or provider was opened. These offline results do not measure live playback stability.

```powershell
cargo test --locked -p alujo-studio --test mix_export -- --nocapture --test-threads=1
```

Unfiltered exports still use the existing paths. Preserve older receipts with their original files and matching engine when the changes affect paths, sound or attribution. Regenerate selected deliveries with the updated build.
