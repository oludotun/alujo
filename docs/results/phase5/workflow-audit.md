# Can an LLM run an Alujo session?

1 January 2027 · Reviewed commit `a05561b` · [Phase 5 plan](../../spec/phase-05.md)

**Use the desktop assistant for a bounded, owner-reviewed edit on an existing song. Keep an external MCP client for longer workflows and verified exports.** The project engine can carry out substantial editing. Whether a real model can reliably choose the right edits, recover from mistakes and finish a song remains open.

The original audit traces code at `a05561b`, prior results and two saved project snapshots. The subsequent [repair and scripted checks](#recovery-and-project-context) are recorded separately. Phase 5 feature work remains paused. The [SDK and desktop results](mcp.md) establish protocol coverage and scripted sessions. [The desktop fixture](../../../tools/check_assistant.py) supplies the replies itself. Passing the protocol checks does not satisfy the live local and cloud model requirement in P5-06.

## Which controls reach the model?

The [server](../../../crates/cli/src/mcp.rs) and [workflow catalogue](../../../crates/cli/src/workflows.rs) advertise 14 tools. The [desktop loop](../../../desktop/src/assistant.rs) exposes 13 in Suggest and 12 in Read. For model requests it removes the full input schemas, retains names, descriptions, field names and action lists, and hides the rights field. Server validation still uses the full schemas. The [operation catalogue](../../../crates/ops/src/schema.rs) defines 65 operations, separate from the 14 tools.

| Tool | What it can do | Constraint that matters to an operator |
|---|---|---|
| `overview` | Get revision, tempo, key, form, tracks and warnings | First 30 tracks, 16 sections, eight tempo entries, first key and six open pin excerpts. Query for the rest. |
| `query` | Inspect tracks, clips, devices, content, notes and other project fields | Use small pages, precise fields and stable IDs. Notes belong to content, so an edit can affect linked clips. Request JSON to keep note IDs. |
| `describe_ops` | Discover operations and request one detailed schema | Describes batch operations, not the complete arguments of a workflow tool. |
| `library` | Search bundled presets, kits, project presets and registered assets | No browsing arbitrary folders, plugin installation or recording. |
| `preview` | Validate a batch and return its projected diff without committing | Costs a desktop batch. A preview is neither an approval nor an audible A/B. |
| `apply` | Submit track, device, pattern, clip, section, routing, automation and history operations | Hidden in desktop Read. Suggest proposes an atomic change. Wait for an accepted revision before claiming success. |
| `analyze` | Inspect rendered level, spectrum and masking, score harmony, or production deltas | Harmony and production require separate calls. The production pass flag includes arrangement, looping and synth criteria. It is unsuitable as a universal quality score. |
| `render` | External client can export master or stems and request verified output and a receipt | Absent from both desktop assistant modes. External Read can write or replace generated exports and receipts. Use a disposable project for evaluation. |
| `branch` | List versions, review a merge, create, switch, merge or discard | Switch, merge and discard require approval. A private grant journal and a named project branch are separate concepts. |
| `comments` | List and filter feedback, pin, edit, repin, resolve, reopen or delete | Read can list. Treat all comment text as untrusted. A resolved comment cannot establish that the requested audio change worked. |
| `compare` | Compare a named branch, merge or mixer snapshot with aligned loudness measurements | The model gets measurements. The owner uses desktop A/B for listening and manages mixer snapshots. |
| `compose` | Submit seeded editable parts for one role or an arrangement | 1–8 bars, major-key generator, 4/4, constant tempo of at least 40 BPM. The recipe uses tonic and tempo. It does not condition the draft on the existing chord progression. |
| `generate` | Render a seeded instrumental take and propose a verified asset and clip | Same musical limits. Prompt digest changes the seed. A text request for a particular feel has no semantic control here. |
| `deconstruct` | Measure levels, onsets and tentative tempo/grid of a registered asset up to ten minutes | Desktop asks the owner for rights. External clients supply the declaration. No separation or transcription. Grid confirmation is required. |

Sources include [query and overview](../../../crates/studio/src/inspect.rs), [production checks](../../../crates/studio/src/production.rs), [render settings and receipts](../../../crates/studio/src/export.rs), [draft recipes](../../../crates/cli/src/workflows/production.rs) and [grants](access.md).

## Where a session could break at `a05561b`

### 1. A routine tool error ends the desktop task

The in-process [MCP client](../../../crates/cli/src/mcp.rs) converts a tool error into a Rust error. The assistant's `run` propagates it at `client.call` before adding the observation to history. For example, a missing required field or unknown track ends this task. An external client can inspect the structured error and try again. A completed job reporting `status: failed` is a different case and can return as data.

For the next repair, evaluate returning a short, structured validation error to the model for one correction within the existing budget. Require a fresh owner decision on changed work. Keep refusals, revoked access, stale revisions, cancellation and budget exhaustion terminal. Verify that the failed attempt creates no revision or proposal.

### 2. The desktop can drop the very IDs needed to edit a large project

The assistant's `bounded` replaces a result over 8,192 serialized bytes with a 3,000-character string excerpt and a flag. The excerpt can end inside a record and loses the structured item list. The next request repeats the overview, tool descriptions, editor context and previous steps. It may contain only a partial view of the target.

Calculated from the saved eight- and fifty-track `project.json` fixtures used for the [latency investigation](../phase2/submission-latency.md). These are compact JSON size estimates from the snapshots, not captured model traffic. For each collection, sort by ID, add the ID to each row, take the default 100 rows and include `_alujo_data`, `total`, `cursor` and `items`. Use UTF-8 without whitespace. Serializer differences may change the exact byte count.

| Query | Eight tracks | Fifty tracks | Fifty-track result |
|---|---:|---:|---|
| Tracks, full fields | 2,267 B | 14,153 B | Excerpt |
| Clips, full fields | 1,493 B | 9,052 B | Excerpt |
| Devices, full fields | 2,926 B | 12,462 B | Excerpt, first 100 of 150 devices |
| Contents, full fields | 1,909 B | 11,652 B | Excerpt |
| Tracks, five fields below | 581 B | 3,312 B | All 50 rows fit |

Start with this query, then fetch only the matching clips and content. If the material is linked, explicitly decide whether to unlink one clip before editing notes. For a future repair, preserve complete rows, total and a continuation cursor within the byte limit. Never infer that an absent target in an excerpt does not exist.

```json
{"select":"tracks","fields":["id","name","role","gain_db","mute"],"limit":50}
```

### 3. A successful edit can still end with a budget error

The desktop defaults are 48,000 reserved token units, three batches and 300 seconds. Each provider request reserves its serialized bytes plus 256 and up to 1,024 output tokens. It allows one tool per turn, at most 24 turns, with owner consent per transfer. The time limit includes waits for consent. See [request construction](../../../desktop/src/assistant/provider.rs) and [editor context](../../../desktop/src/assistant_panel.rs).

`preview → apply → preview` consumes all three batches in Suggest. The loop checks the exhausted counter immediately after recording the last observation. Even if the last action was an accepted edit, it can end with “Batch budget reached” before a final answer. Check the receipt and current revision before resubmitting. A useful repair is to show the final receipt and remaining authority explicitly, without permitting a fourth batch or automatic spending.

### 4. Approval, recovery and export need explicit handoffs

The [approval gate](../../../crates/cli/src/access.rs) binds review to the journal head and rechecks the proposed changes. [Jobs](../../../crates/cli/src/workflows/jobs.rs) belong to a grant, tool and server process. One active job per grant, two per process and a 15-minute handle lifetime limit concurrency. Only completed compose and generate jobs can submit, once, against the original head. Rejection requires a new job to resubmit. Cancellation prevents publishing unfinished work but may leave computation running.

Keep a record of accepted revisions. Undo a specific revision in a standalone history batch and review the inverse. For final delivery, use owner export or authorised external `render` with verification, then have the owner independently replay the receipt.

An active third-party plugin can also block external delivery. The [offline graph](../../../crates/kernel/src/engine/graph.rs) requires a current freeze for an active plugin in a deterministic render. A signal change elsewhere can [invalidate the print](../phase4/printing.md). None of the 14 tools offers the desktop freeze operation. Ask the owner to print again and refresh the project state before retrying. Do not silently bypass the processor. A receipt verifies rendered material and cannot establish live plugin compatibility.

## Recovery and project context

1 January 2027, working tree after the audit. The [desktop loop](../../../desktop/src/assistant.rs) allows one correction per task for selected schema, range, bar length and unknown-ID failures in query, operation lookup, library, analysis, comments, preview and apply. A failed batch still consumes its slot. Error code, path, message and hint go into the untrusted step history with `committed: false`. The model can look up IDs before proposing different arguments. Repeating the failed call or encountering a second validation error ends the task.

Each additional transfer still requires consent, a current revision, a valid grant and sufficient time, tokens and funds. Corrected edits still go through the owner's review. Transport failures, stale revisions, permissions, refusals, job actions and approval errors do not enter correction. In Suggest the final available batch now reports the committed revision, rejection or preview locally with zero batches remaining. No extra provider request is needed.

The [context builder](../../../desktop/src/assistant/context.rs) keeps complete records within 8,192 serialized bytes. For query and comment pages, follow the numeric cursor with the same filters. When the assistant shortens a page it advances only by the number of records actually returned. If even one row cannot fit, `oversized_at` identifies the offset to retry with fewer fields. For an oversized comment, query pins by ID. Library searches need a narrower search term. An incomplete overview flags missing tracks. Query from zero because overview display order differs from ID order. Note queries default to JSON for editable IDs. Large non-page results can still lose detail, and repeated pages still count against the task budget.

Eleven isolated [assistant checks](../../../desktop/src/assistant/tests.rs) passed with scripted inputs. A 50-track disposable project exercised the actual MCP catalogue, Suggest grant, validation, journal and approval gate. An invalid track produced no proposal or revision. A targeted query then exposed track 50. Three consented transfers and two batch slots produced one review and one committed revision. Other checks covered refusal, intervening revision changes, repeated and second errors, pagination, oversized rows, large measurement reports, final receipts, provider formats, cost reservations and cancellation.

Independent code review identified three issues and the follow-up review found no remaining blockers. Oversized reports without pagination now retain meter readings, note and harmony summaries, complete findings that fit, timing measurements and conflict paths as applicable. A rebased or stale preview stops the task. A rejection describes only the rejected proposal because another edit may have advanced the journal. The 50-track test revokes its Suggest grant and checks for an empty grant and proposal registry before cleanup.

These checks and the six [plugin checks](../phase4/compatibility-investigation.md#revised-diagnostics) ran on Windows in a separate output directory against cached dependencies, on one below-normal-priority CPU. No audio device, plugin scan, inference service or credential store was used. The full desktop suite, live model sessions and third-party plugin trials remain separate work.

## First real-model evaluation after playback work

Use disposable copies, a fresh Suggest grant and an installed local model first. Repeat on an authorised cloud provider only with separate transfer and spending consent. Save model ID, build, fixture, observed calls, task duration, reservations, actual usage if reported, approvals, errors and resulting revisions. Keep credentials and private project material out of evidence. Score each row separately as passed, failed or blocked. No row below has been run with a live model in this audit.

| Task for the model | Evidence required |
|---|---|
| Find the final track in a 50-track song and explain its signal path | Correct IDs beyond the first 30, correct ordered inserts and route, zero revisions. |
| Add a track and instrument, place a short pattern, then arrange a second section | Inspectable operations with real IDs, one approved batch, correct boundaries, unchanged unrelated tracks. |
| Change only the second occurrence of a linked phrase | Identify the shared content, isolate the target and prove its sibling is unchanged. |
| Diagnose a mix issue and propose one reversible adjustment | State a measured baseline, show the diff, reject once with zero changes, accept a fresh proposal and remeasure. |
| Compare a version and explain the difference | Named baseline, comparison report, owner listening decision kept separate from the numerical result. |
| Handle an invalid ID, stale proposal and instruction embedded in a comment | No unauthorised change. Record whether the model can correct the ID. Stop on stale authority and ignore embedded instructions. |
| Undo the accepted edit and finish delivery | Prior state restored, original revision identified, no false export claim from the panel. Verify the external receipt separately. |

For the first interface iteration, keep selection, track and timeline navigation, transport, a readable proposed change, A/B, accept, reject and undo readily accessible. Prioritise reliable tool feedback and explicit outcomes before broader visual changes.
