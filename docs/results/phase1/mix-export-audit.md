# Mixing and export correctness audit

1 January 2027 | Windows x64 | `4291656` | [Probe](../../../crates/studio/tests/mix_export.rs) | [Two identical runs](mix-export-audit.json)

**Historical baseline. See the [repairs and repeat checks](mix-export-fixes.md).** Avoid distributing an older selected export folder with dry stems enabled. Check each file individually. An excluded take can be present even when verification succeeds and the receipt reports zero stem error. The [verifier](../../../crates/studio/src/export.rs) checks that replay reproduces the bytes and metadata. The same selection and attribution decisions run twice.

The [CLI](../../../crates/cli/src/studio.rs) and [MCP tool](../../../crates/cli/src/mcp.rs) expose these export settings. The probe calls the studio API directly. In particular, treat `--tracks` combined with `--dry` as unsafe for sharing on the audited build.

The fixture uses isolated stereo signals at 48 kHz. Track A contributes 0.125 on the left, B contributes 0.5 on the right. Clip and project duration are 6,000 frames unless stated. There is no master processing. Amplitudes below are linear.

| Priority | Reproduction and observed output | Repair criterion |
|---|---|---|
| 1 | Select A with 32-bit WAV, stems, dry and verification. The decoded master contains only A. All five files verify, including dry B at peak 0.5 with an empty recording list. Stem error is zero. | Omit excluded dry files, or explicitly silence and label them. Trace dry taps before mute. Check the actual deliverable list and contents independently of replay. |
| 2 | Select the unity return fed by A. The selected master and through-master return both read 0.25 at frame 500. Solo and ordinary return stem both read 0.125. | Keep A's feed to the return without its parallel direct output. Compare a selected return with return solo, including nested buses. |
| 3 | Key A's compressor from B. Full post-fader A and solo A agree at 0.026466 at frame 5,000. Selected A and its through-master stem both read 0.125. | Preserve the detector signal while excluding B from the audible output. Require equality with solo in the identity-master fixture. |
| 4 | End the recording at tick 960, add 40 ms delay, then export ticks [960, 3840). All 4,500 frames match the exact full-render slice. Peak is 0.03125. The verified WAV lists no original recording. | Include earlier contributing sources in range disclosures, conservatively when effect history cannot be narrowed. Preserve existing dry-range exclusions for unrelated clips. |
| 5 | Attach a hash-valid synthetic identity freeze to A with a second unrelated track. Full render matches the original. Selecting A or asking for through-master stems returns `E_IN_USE`. | Separate listen routing from saved project identity. Reuse a print only when its actual upstream dependencies still match. Continue rejecting stale or inseparable prints. |

## Trace and scope

- [Selection and publication](../../../crates/studio/src/export.rs) expand upstream inputs and mute other leaves. [The graph](../../../crates/kernel/src/engine/graph.rs) captures dry samples before strip mute. Export writes all dry buffers. The reported residual compares quantized leaf stems to the master and excludes dry files, groups and returns.
- The same selection rewrites track state when producing through-master stems. It differs from the [solo graph](../../../crates/kernel/src/engine/graph/mix.rs), where detector inputs remain available and return solo excludes parallel dry routes. Mute changes also alter the [project freeze key](../../../crates/model/src/rules.rs).
- [Disclosure](../../../crates/ops/src/provenance.rs) traverses audible routes and filters clips by tick overlap. This misses pre-mute dry material and contributions from earlier effect history. The [documented stop at project end](../../spec/phase-01-engine.md) still applies. Extend the project to keep a tail.
- Controls passed for strip mute on all three taps, pre-FX, pre-fader and post-fader gains, group inclusion, sibling exclusion, midpoint gain automation, and sample equality of exact master, dry and post-fader ranges. No live device, third-party binary, physical loopback, real recording or provider was used. The freeze is synthetic. This audit leaves production behaviour unchanged.

## Reproduction

```powershell
cargo test --locked -p alujo-studio --test mix_export -- --nocapture --test-threads=1
```

The original audit checked healthy controls and printed `MIX_AUDIT` measurements for open cases. The updated test asserts the repaired behaviour and prints fresh measurements. Local runs used a separate test executable linked to cached dependencies on a single below-normal-priority CPU.
