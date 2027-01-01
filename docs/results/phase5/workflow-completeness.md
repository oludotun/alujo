# Can the assistant complete desktop production workflows?

1 January 2027 | Windows x64 | Production code at `b88e535` | [Offline probe](../../../desktop/src/assistant/workflows.rs) | [Two matching runs](workflow-completeness.json)

**Historical findings.** See [workflow fixes and repeat measurements](workflow-fixes.md). The linked test and command now exercise the repaired behaviour.

**Use Suggest for narrow, reviewable changes. Verify the musical result of a compound edit before accepting it.** A successful proposal can change a label while leaving the performance untouched. The desktop assistant also lacks some information needed to plan edits safely. Phase 5 feature work remains paused.

## What the probe established

1. **Moving or duplicating a section changes the label alone.** In a one-track project with a bar-2 hook, both `section.move` and `section.duplicate` put a section at bar 3. Neither changed clips, markers or automation. Preview, approval and undo all worked. This matches the low-level [operation definitions](../../../crates/ops/src/schema.rs). The desktop [Move section command](../../../desktop/src/edit.rs) additionally splits and repositions clips, shifts intervening material and transforms song maps. A client has to reconstruct those rules. Preserve existing journal semantics and distinguish label edits from an arrangement move.
2. **A timeline query can miss notes that play in the requested bar.** The bar-2 clip query returned one clip. The same range applied to JSON notes returned zero. Querying by its content ID found the note at local tick zero. [Query](../../../crates/studio/src/inspect.rs) filters stored coordinates. The [desktop tool hint](../../../desktop/src/assistant/context.rs) only says ticks. Clients must account for clip starts, offsets, loops, links and transposition. Editing the shared content affects other occurrences. For a one-off change, check the links and isolate the target first.
3. **The assistant cannot inspect a small part of a dense lane.** A 100-tick window containing one point, filtered to one lane and only `id` and `points`, still returned all 500 points from MCP. Range filtering applies to top-level rows. The desktop correctly identified the oversized row but delivered zero point data under its 8,192-byte observation limit. Paging lanes cannot page points. Guessing an index for `automation.splice` risks replacing the wrong part of the curve.
4. **Discovery can consume the task budget before an edit.** All 65 individual schemas retained their properties in the desktop observation. Requesting three in succession repeated the earlier schemas in later requests, blocking the next request at the default cap. The existing [eight evaluation controls](evaluation.md) cover shorter sequences.

### Routing experiment

The task adds a return, inserts reverb and connects Keys at -12 dB without changing its dry route. Both successful paths committed the three operations in one reviewed batch. A follow-up query verified the send. The test separately checked the device chain, gain, dry route, replay hash and grant cleanup. There was no listening test.

| Scripted path | Cap | Units reserved | Requests | Outcome |
|---|---:|---:|---:|---|
| Fields supplied by script | 48,000 | 18,073 | 3 | Approved, verified, answered |
| Look up track, device and send operations first | 48,000 | 31,250 | 3 | Fourth request did not fit. Zero proposals or edits |
| Same lookups and edit with diagnostic headroom | 160,000 | 87,680 | 6 | Approved, verified, answered |

These are conservative [reservations](../../../desktop/src/assistant.rs), including escaped bytes, framing and output allowance. No provider usage or fees were measured. The scripted replies know the payload in advance even when requesting schemas. This isolates the cost of discovery. The higher cap was used only in a disposable task.

## Desktop workflow coverage

The [command registry](../../../desktop/src/settings.rs) has 82 entries. Of these, 43 declare a primary operation, covering 24 distinct names. Including the editor operation lists gives 55 distinct names, all in the 65-operation catalogue. The other 39 commands include selection, transport, navigation and project lifecycle actions. These counts describe wiring. They cannot establish task completion. The negotiated catalogue exposed 14 external tools, 13 in Suggest and 12 in Read.

| Producer request | Available route | Limit or handoff |
|---|---|---|
| Find the selected passage and change only those notes | Inspect clips, then notes by content, unlink as needed, check the result | [Panel context](../../../desktop/src/assistant_panel.rs) takes up to 32 selected clips with no total or truncation flag, one active note and a tick. It omits the audio edit range and multi-note selection. Project queries cannot recover UI selection. |
| Move a chorus or insert time on a linked group | Individual split, move, map, comment and automation operations | No single equivalent to the desktop section or ripple builders. The [arrangement defects](../phase3/arrangement-audit.md) also affect the intended reference behaviour. |
| Make a variation of a pattern | Duplicate, unlink, query the new content and edit its notes | `clip.duplicate` is linked by default. A partial loop occurrence may first need splitting. A simple unlink is covered in the earlier evaluation. |
| Adjust a clip, crossfade or comp a take | Edit clip fields and create or split pieces | Overlap, fade trim, take coverage and group rules live in the [desktop editor](../../../desktop/src/audio_edit.rs). There is no dedicated comp or crossfade tool. |
| Set levels, route a send or automate an insert | Track, device, send and lane operations with preview and review | Routing verified above. Range edits to large lanes lack point-level inspection. |
| Try a mix, compare and roll back | Branch, compare, history undo/redo and version naming | [Compare](../../../crates/cli/src/workflows.rs) supplies measurements. Audition and mixer snapshot capture or selective recall remain desktop actions. |
| Act on feedback | List pins, inspect targets, propose edits, verify, then resolve | Resolution records a decision. It cannot verify a musical change. Keep stale and detached targets visible. |
| Draft a part or inspect reference audio | Compose, generate and deconstruct with the documented [job limits](mcp.md) | Native recipes and analysis only. The owner confirms rights. Semantic prompt following, separation and transcription remain open. |
| Open or back up a project, import files, record or install plugins | Owner operates the desktop or separate local tooling | The session is scoped to one project. Asset metadata operations do not import arbitrary files. Preserve file, device and installation boundaries. |
| Check and deliver a mix | Analyze in desktop. Use the owner export UI or an authorized external [MCP render](../../../crates/cli/src/mcp.rs) with verification | No desktop assistant render tool. Keep a receipt and have the owner audition the deliverable. |

The table combines the probe, source review and [previous workflow evidence](workflow-audit.md). The current probe directly exercised section operations, undo, inspection, catalogue discovery and routing. No real model, UI automation, hardware, plugin process or external service was used.

## Recommended order after the playback gate

1. Repair and test the arrangement rules first. Share the corrected edit builders with the assistant through explicit, revision-checked previews. Show affected objects and preserve one-step undo. Keep label operations compatible.
2. Provide a timeline view of note occurrences with source IDs, a paged point query with boundary values, and explicit selection counts and omissions. Test loops, shared content, more than 32 selected clips and oversized lanes.
3. Retain compact field summaries after schema discovery. Repeat the same three-lookups, one-review routing task at 48,000 units and require the verification and final answer to fit. Preserve validation, grants and per-request consent.
4. Add these cases to the real-model evaluation after the offline cases pass. Score intended project changes, unaffected material, verification, refusals and rollback separately.

## Reproduce

```powershell
cargo test --locked --manifest-path desktop/Cargo.toml --target-dir target/workflow-check --lib -- --exact assistant::workflows::completeness --nocapture --test-threads=1
```

Inspect the emitted `WORKFLOWS` JSON. Passing the diagnostic means it completed its control assertions. The run used isolated test binaries linked to cached dependencies with one below-normal-priority CPU. The existing 15 offline assistant and evaluation checks also passed.
