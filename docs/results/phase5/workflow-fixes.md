# Assistant workflow repairs

1 January 2027 | Windows x64 | Local changes based on `b88e535` | [Initial audit](workflow-completeness.md) | [Repeat results](workflow-fixes.json)

**The six-request routing exercise now finishes within the unchanged 48,000-unit budget.** It discovers three operation schemas, proposes one batch, verifies the send after approval and returns an answer. Two scripted runs agreed. [All eight earlier controls](evaluation.md) passed again at the default cap. Real-model behaviour is still unmeasured. Phase 5 feature development remains paused.

## Using the corrected workflows

1. **Move or copy the performance.** Query `sections` for the ID. Use one [arrangement operation](../../spec/phase-01-ops-reference.md#arrangementmove) alone in a preview or proposal at the current revision. `bar` is the one-based position in the final arrangement. Set `fixed_tempo` to true to leave tempo and meter in place. Duplication inserts after the source and shifts later material. Both use the [shared editing code](../../../crates/ops/src/ops/arrangement.rs). Existing `section.move` and `section.duplicate` keep their label-only semantics. The probe approved and undid each of the four operations, checked clips, markers and automation, and reopened the journal.
2. **Find notes that occur during a passage.** Use `timeline_notes` with a half-open song-tick range. It reports occurrences, including trims, cycles, humanised timing and transposition. The source note ID, content ID and clip ID identify shared material. The test finds the bar-2 occurrence whose local onset is zero. The original `notes` view still uses local coordinates. Check links before changing shared notes. A score occurrence does not establish that a muted or probabilistic note sounded. For large expansions, filter by clip or narrow the time range.
3. **Inspect automation by point.** Use `lane_points` with `where.id` set to the lane ID. Follow cursors with the same filters. Each point has its original zero-based index. The window includes the insertion index, count, surrounding points and values at the first and last included ticks. A 100-tick query now exposes the intended single point out of 500. The original whole-lane query remains available. Refresh before proposing a splice after any revision change.
4. **Use selection context.** The [desktop panel](../../../desktop/src/assistant_panel.rs) sends the active track, clip, note, cursor, selected note and clip IDs, both totals and incomplete flags. It includes the current audio range and ripple scope when that editor is open for the active clip. The bound is 256 IDs per kind. The 50-clip selection arrived in full. A 300-item fixture reported the exact totals and both omissions. Narrow incomplete selections before editing.
5. **Discover operations economically.** The [desktop adapter](../../../desktop/src/assistant/context.rs) derives compact field signatures from the full catalogue. It drops repeated examples and replaces used signatures with their committed revision after approval. Failed or rejected proposals retain the lookup information. All 67 operation signatures were available. The server retains full schemas, validation, consent and review.

Example arguments for the two independent queries and two separate single-operation batches follow. Substitute actual IDs and the current base revision.

```json
{"select":"timeline_notes","range":[61440,122880],"limit":16}
```
```json
{"select":"lane_points","where":{"id":"lan_keys"},"range":[61540,61640],"limit":16}
```
```json
{"base":1,"ops":[{"op":"arrangement.move","id":"sec_hook","bar":3}]}
```
```json
{"base":1,"ops":[{"op":"arrangement.duplicate","id":"sec_hook"}]}
```

## Independent review

The compact catalogue now keeps alternative comment targets from `oneOf` schemas. The panel filters deleted IDs before counting and truncating selections. The [inspection code](../../../crates/studio/src/inspect/timeline.rs) builds result rows for the requested page and evaluates lane boundaries in sample frames, consistent with playback at tempo changes. The scripted checks exercise compact target discovery and a one-point window in a 500-point lane.

## Measured budget

| Scripted path | Initial audit | After repairs |
|---|---:|---:|
| Known fields, three requests | 18,073 | 18,409 |
| Three lookups then routing, default cap | Stopped before proposal | 41,732 |
| Same six requests with extended cap | 87,680 | 41,732 |
| Six requests with expanded selection and one recent change | No baseline | 42,776 |

The matched six-request run reserved 52.4% fewer units. The known-fields control cost 336 more because the new hints are included every turn. These are conservative reservations for a specific scripted fixture. Larger songs, prior conversation and different tool sequences can still exhaust the budget. The scripted provider already knows the arguments. This measures the delivery and cost of available context. A real model still needs to demonstrate that it can use it.

The [offline regression](../../../desktop/src/assistant/workflows.rs) uses the real MCP client, disposable Suggest grants, scripted consent, proposal approval and journal replay. No live provider, paid service, audio device or real plugin was used. The verification run used isolated binaries linked to cached dependencies on one below-normal-priority CPU.

```powershell
cargo test --locked --manifest-path desktop/Cargo.toml --target-dir target/workflow-check --lib -- --exact assistant::workflows::completeness --nocapture --test-threads=1
```
