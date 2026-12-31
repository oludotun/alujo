# Phase 4 review · 31 December 2026

Windows x64. The review covers the isolated bridge, scanners, CLAP and VST3 hosts, device editing, automation, routing, freeze, export, replay and packaging introduced from `974d021` through `13a4e7d`. It uses the [Phase 4 design and gates](../../spec/phase-04.md) as the checklist. The tests use private project folders, known open-source examples, disposable derivatives and synthetic signals. No playback or recording device is opened by this review.

## Failures reproduced before repair

| Path | Observed problem | Correction and regression |
|---|---|---|
| Note clips → hosted instrument | A disabled native voice in the same chain suppressed all events to the active host. The first sample was zero instead of 0.125. | The selected hosted instrument takes its notes independently of a native voice's bypass. Bypassing a hosted instrument also respects an explicit fallback voice. See `review_hosted_notes_ignore_bypassed_native_voice`. |
| Pre-effect send → freeze | A missing effect on the source prevented a print taken before that effect. The original graph tried to open every active processor. | The compiler walks the graph backwards from each requested tap, accounting for the dry feed, solo paths, existing prints and sidechains. A missing processor still stops a print that needs it. See `review_freeze_only_opens_plugins_feeding_the_requested_tap`. |
| State restore → latency compensation | A VST3 test processor changed from 0 to 37 frames when restored. The original host accepted the state with the old delay. | CLAP and VST3 check latency after state load and processing. A change stops that child and prevents the affected print. `rejects_uncompensated_latency_changes` covers restore and a parameter edit. Dynamic compensation changes still require reconfiguration. |

## Additional corrections

| Finding | Repair |
|---|---|
| A live fader patch could reuse an obsolete master or return print. | A changed freeze key forces a new graph. Ordinary mixer edits without frozen devices keep their existing fast path. |
| Reprinting an upstream varying effect could leave a downstream print valid under the same key. | Unfreezing and reprinting clear dependent later taps, sends, bus and sidechain prints in the same edit. Automatic printing refreshes dependent prints together. Independent tracks keep their prints. |
| A multichannel track freeze captured only the last stereo insert. | Track printing captures the active stages on a multichannel strip. Frozen native sources that cannot be insert taps are rejected during model validation. |
| A muted source still played through a pre-effect send. | The send follows the source mute ramp. The separately recorded dry stem is preserved. |
| A valid later print could conceal damaged state or earlier printed assets from verification. | Asset checks cover device and preset state and prints by bounded size and content digest, without executing plugins. |
| Parallel workers could use the same temporary filename. | Atomic writes use exclusive, unique temporary files with cleanup on failure. |
| Two scanner windows could overwrite the other window's results. | The scanner merges a single result under a catalog lock after the child finishes. It checks the binary digest again, refreshes old successful cache entries and retains the blocklist. A per-file I/O error is reported and the remaining files are tried. |
| A failed event batch could leave a voice sounding in a later block. | Event overflow silences the insert until restart and aborts offline printing. The bridge limit remains 256 events per block. |
| A varying baseline could obscure failed recall of a repeatable edited sound. | Restore is compared against the edited pair. The repeatability cache version changed so older classifications can be regenerated. |
| An oversized CLAP state could fill the save buffer exactly. | A spare byte detects overflow before the asset is committed. |

## Local results

- All 112 enabled core tests passed. The focused kernel rerun passed 34 tests, including the final pre-effect mute, frozen sidechain, explicit voice fallback and note-dispatch assertions.
- All 103 enabled desktop tests passed, including six shared-engine integration cases. The three opt-in desktop plugin checks passed separately with private catalogs. The paced scanner run processed 500 paths in 36.24 seconds and preserved the 25 blocked entries on reload. These paths reuse two binaries.
- The nine opt-in host tests passed, including the latency transition. The bridge tests also passed malformed-block fuzzing, hung-child cleanup, late-response disposal, suspension and the buffered callback allocation check.
- With both fixture plugin files renamed, the multichannel print rendered the same samples. A fresh CLI-only folder containing the relocated project returned `verified: true` for the automated, varying VST3 example fed by the CLAP instrument. The verified master PCM digest on this run was `b5f295552c0ddafb3bf5b8b055a7e90e0dc3662713df4f99ab125e6e0ea3203a`. The deliberately varying effect means a new performance can have a different digest.
- Formatting, specification consistency, math feature isolation and five live-edit script tests passed. The Phase 0 checker read existing evidence. Its historical timing warnings are not new device measurements.

## Reproduce

Run the repository release checks in [CONTRIBUTING](../../../CONTRIBUTING.md) and the [host tests](../../../plugins/README.md#checks). The Windows fixture job in the [plugin workflow](../../../.github/workflows/plugins.yml) shows how to create the trusted folder and run the opt-in checks. Use a fresh `ALUJO_HOME` for each case. The [desktop guide](../../../desktop/README.md#use-a-third-party-effect) covers the controls.

## Boundaries

The [offline preview limits](printing.md#operating-limits) still apply. No commercial plugin suite, paid licences, audio hardware, macOS Audio Units, external publication, long-duration crash run or second computer were used. Generic controls and fixture checks cannot establish commercial editor compatibility, live monitoring in an open editor, ten-second editor recovery or full note expression. Grouping is limited to eligible adjacent effects. Output tracks use separate instrument instances. These remain release considerations. The Phase 4 acceptance gate remains open.
