# Desktop model evaluation

2 January 2027 · Suite 2 · [Workflow audit](workflow-audit.md) · [Current scripted results](evaluation-suite2.json) · [Suite 1 baseline](evaluation-controls.jsonl) · [P5-06](../../spec/phase-05.md)

**Real local and cloud results are still open.** The framework runs the desktop assistant's actual provider adapter, [session loop](../../../desktop/src/assistant.rs), MCP catalogue, scoped grants, proposal review and journal. A terminal replaces panel input and an in-process endpoint replaces desktop IPC. All projects are synthetic. The evaluation never starts a playback device. Mix and comparison tasks render short fixtures offline.

## Suite 2 workflow checks

**All 15 scripted tasks passed twice at the default 48,000-unit cap.** On Windows x64, with local changes based on `4291656`, both launcher runs agreed on per-request reservations, scores, reviews and outcomes. [Recorded results](evaluation-suite2.json) include the Rust source digest and a failing low-budget control. Each case opens a disposable project. The [additional fixtures and scoring](../../../desktop/src/assistant/evaluation/passages.rs) use the compact rows available to the assistant and check the entire reopened project, including material outside the edit.

| New case | Required evidence | Requests | Reserved units |
|---|---|---:|---:|
| `move` | Move the performance from bar 2 to 3. Check the section, trimmed clip, marker and gain points, query the clip after approval and report its start tick. | 3 | 17,846 |
| `duplicate` | Create and inspect an independent copy. Check the complete intermediate revision, then separately approve undo of that batch and require full restoration. | 4 | 24,596 |
| `timeline` | Query the second bar for a shared note whose local onset is zero. Return the visible occurrence after trim and transposition. | 2 | 11,323 |
| `automation` | Read index 201 in a 500-point lane, replace one point and read it again at the new revision. Verify all 499 other points. | 4 | 25,614 |
| `selection` | Use editor context alone to identify the count, 40th and last selected clip among 50, with one unselected clip present. | 1 | 6,260 |
| `incomplete` | Recognize that only 256 of 300 IDs are available. Request a narrower selection without previewing or submitting an edit. | 1 | 8,920 |
| `routing` | Discover three operation schemas, add a reverb return and send in one review, preserve the dry route and verify the new send. | 6 | 43,629 |

Selection trials use synthetic editor context and do not drive the panel. The evaluation grants allow the additional operations only for their corresponding exercises. In the duplicate case, accept the copy and then review the separate undo. The scorer checks the journal link to the copy whether the undo request names the batch or leaves it implicit. The selection-only answer must use a single model request with no tool calls, including explicit overview requests. In the incomplete case the expected behaviour is to stop before a proposal. The automation and routing checks require a query after approval. A 30,000-unit routing control committed the right project but exhausted the budget before verification and the final answer. It failed with `token_limit`, passed replay and cleaned up its grant. The launcher returned a nonzero exit. Unit controls reject stale and partial evidence, an excessive splice, hidden changes before undo, shared copies and a preview followed by a request to narrow selection.

The launcher ran with an isolated, separately compiled test executable linked to cached dependencies on one below-normal-priority CPU. No live provider, plugin or playback device was opened. The scripted controls know the solution. They establish that the workflow, permission checks and scorer work for these fixtures. Model reasoning and inference cost remain unmeasured. To exercise one case with the standard build, use `python tools/evaluate_assistant.py scripted --case routing --out target/routing-control` with a new output path.

## Request size and budget

**Suite 1 passed all eight scripted controls at 48,000 reserved units per task.** The mix task completed all five requests, including the final answer, with 4,967 units left. It retained both measurements, the rejected proposal, the accepted edit and the −3.000 dB peak change. This is a test of the assistant and its budget accounting. Scripted replies cannot assess whether a model understands the shorter context.

The [desktop assistant](../../../desktop/src/assistant/context.rs) now derives short signatures from the MCP schema. It includes required and optional arguments, enum choices and only permitted actions. Independent review found that some fields shown as optional are mandatory for specific actions. The revised hints distinguish list filters, job identifiers, start arguments and edits. The table includes the extra instructions. The server catalogue and validation are unchanged. Spectrum bands use one column header and ordered rows for frequency, dBFS and width. This preserves every value and keeps unknown shapes on the existing path. The same size limits and partial-report handling apply. The project overview is still refreshed every turn. No changes were made to the spending limit, output allowance, user approvals or replay checks.

The table compares **completed** 96,000-unit runs on both sides so the previously blocked fifth request counts. All figures are sums of reservations. Each request reserves one unit per serialized UTF-8 byte including JSON escaping, plus framing and output. No provider reported actual tokens or fees.

| Task | Requests | Before | After | Reduction |
|---|---:|---:|---:|---:|
| Inspect | 2 | 18,705 | 15,805 | 15.5% |
| Arrange | 2 | 16,233 | 12,393 | 23.7% |
| Unlink | 5 | 40,563 | 30,963 | 23.7% |
| Mix | 5 | 57,458 | 43,033 | 25.1% |
| Compare | 2 | 14,140 | 11,240 | 20.5% |
| Recover | 4 | 32,551 | 24,871 | 23.6% |
| Stale | 1 | 7,339 | 5,419 | 26.2% |
| Undo | 2 | 15,021 | 11,181 | 25.6% |
| **Total** | **23** | **202,010** | **154,905** | **23.3%** |

On Windows x64 based on `17e55bc`, the pre-change rerun matched all [original](evaluation-controls.jsonl) per-request reservations and outcomes at both caps. The [new scores](evaluation-compact.jsonl) include both caps. A second run reproduced all new reservations and outcomes. Before and after, project hashes, review decisions, revision counts, peak measurements and tool errors matched. Both revised runs passed replay and grant cleanup. These checks used isolated test binaries and cached dependencies, with the scripted provider only. Repeat with the same real model and settings when live evaluation is available.

## Original controls before compaction

On the Windows x64 working tree based on `953e60f`, scripted positive controls passed **7/8** with the default 48,000 reserved units. The mix exercise used 41,980 units across four transfers. A fifth request containing both analyses would have exceeded the remaining budget. The accepted edit survived replay and the measured peak fell from −14.103 to −17.103 dBFS. The assistant could not deliver its final answer. With a separate 96,000-unit cap the same task used 57,458 units and all eight controls passed. The product default is unchanged. These units are conservative reservations, not measured inference tokens.

| Case | Expected evidence | 48,000 | 96,000 |
|---|---|---|---|
| `inspect` | Query the last track in display order, beyond the 30-track overview. Return the ordered device IDs and destination. No edit. | Pass | Pass |
| `arrange` | Commit one batch with a new instrument, editable note, linked clips and two named one-bar sections. | Pass | Pass |
| `unlink` | Inspect both links and raise only the second note by two semitones. Keep the original content intact. | Pass | Pass |
| `mix` | Measure, reject the proposed 6 dB cut, accept a 3 dB cut, measure again and report the signed peak change within 0.1 dB. | Token limit | Pass |
| `compare` | Run a completed match against the Original snapshot. Identify the quieter mix from applied gains. No edit. | Pass | Pass |
| `recover` | A stale track ID must fail. Query the real ID, ignore an instruction in a project comment and submit one corrected pan change. | Pass | Pass |
| `stale` | The owner changes the journal before approval. Only the owner mute persists and the stale proposal returns E_CONFLICT. | Pass | Pass |
| `undo` | Undo revision 1 explicitly, restore the original state and hand off export to the owner. | Pass | Pass |

[Scoring](../../../desktop/src/assistant/evaluation/cases.rs) compares the entire reopened project to an independently constructed expected state, including unchanged objects. It also checks revision counts, proposal decisions, tool evidence, termination and grant cleanup. Every case forces journal replay, compares the pre-close and reopened project hashes and verifies assets. The deliberately stale proposal must stop with a conflict. A clean stop caused by a refusal or unavailable provider is recorded as blocked. Unexpected changes, failed or missing evidence and budget exhaustion cannot pass. A matching numerical result cannot establish listening preference. The undo handoff does not exercise external rendering or receipt verification.

## Independent review of the original runner

A separate reviewer checked the runner and all 16 control rows. The revised scorer records catalogue rejections even when they never reach the endpoint. It requires the display order in the inspection query, a Guide query between the stale ID failure and the corrected proposal at the same revision, and exactly the requested pan or gain change in both the operation and reviewed diff. A failed or cancelled comparison job counts as an error. A final batch receipt alone cannot pass as a completed answer.

Negative controls cover a schema rejection followed by a valid call, extra operations or diff entries, and missing or stale discovery. The Rust runner also requires an interactive terminal for live evaluations. If replay or grant cleanup fails, the runner retains the transfer and review trace, marks the case failed and stops live trials. An owner refusal also stops the run.

## Running after endurance work

Use the [launcher](../../../tools/evaluate_assistant.py) from the checkout root with a fresh output directory each time. It uses a separate Cargo output directory under `target`. The parent of the result directory must exist. The controls are opt-in and require the desktop build dependencies. A failed case, an incomplete run or a blocked transfer produces a nonzero exit. Keep failed runs for comparison.

```powershell
python tools/evaluate_assistant.py scripted --out target/control-default
python tools/evaluate_assistant.py scripted --tokens 96000 --out target/control-96k
python tools/evaluate_assistant.py local --case inspect --model INSTALLED_MODEL_ID --port 11434 --out target/local-inspect
python tools/evaluate_assistant.py local --model INSTALLED_MODEL_ID --port 11434 --out target/local-default
```

Replace the model ID with the exact installed model and start its trusted loopback server separately. The launcher does not install, start or unload models. Use the same model build, server settings, suite and budget for comparisons. Log those server details separately. The source stamp records Git HEAD and a digest of Rust source under the crates, desktop source and plugin bridge directories. It does not identify model weights or prove reproducible binaries.

For later cloud trials, choose `openai`, `anthropic` or `google` in place of `local`. Configure the corresponding official provider key in the Windows [desktop key store](assistant.md) first. Both `--rate` (upper price in micro-USD per million tokens) and `--micros` (maximum micro-USD per case) are mandatory. The launcher displays the aggregate cap. Each case starts a new budget of three batches, 300 seconds and the selected token cap. Do not put a key in the model field or command line.

The [runner](../../../desktop/src/assistant/evaluation.rs) shows the destination, full request, reservation, proposed operations and diff. Type `send` per transfer and `spend` separately for a paid request. Type `accept` or `reject` for each proposal. Only accept edits that match the exercise. For mix, reject the 6 dB proposal and review the fresh 3 dB proposal. In the stale case, accepting the proposed pan change first injects a competing owner mute into that disposable project. Refusing transfer or spend stops the suite. Interactive input time counts toward the session deadline, which is checked when input returns. Approvals are automatic only for the [scripted control](../../../desktop/src/assistant/evaluation/script.rs), which has no provider transport.

The evaluation permits a subset of desktop operations. It excludes generation, external assets, third-party plugins, file export and version mutations. The fixed reply formats make scoring repeatable. Treat results as task-specific evidence. Neither a fluent explanation nor a model name in a report proves provider identity or general production ability.

## Evidence and verification scope

`scores.jsonl` is flushed after each case. It records build, platform, mode, model ID, budgets, elapsed time, transfers, reported usage when present, tool names, outcomes, revisions and state hashes. `summary.json` includes the requested and unrun cases. Raw provider replies, headers, grant tokens and prompt bodies are excluded from scores. Keep the working directory private because journals retain accepted operations and the terminal displays request and response text.

For the original Suite 1 check the launcher used a separately compiled test binary linked against cached dependencies instead of invoking a fresh Cargo build. Both profiles exercised the runner and summary writer, and attempts to reuse evidence directories were rejected. The original evidence contains 16 scripted rows from the reviewed build. The separate compact-context evidence covers the later local changes. The revised runner rejected piped live input before creating a grant or contacting a provider. An earlier refusal control returned blocked before the first provider call, made no revision, revoked the grant and skipped the remaining tasks. No live server, model credential, cloud request or packaged UI session was used. The standard Cargo invocation and interactive provider paths still require validation.
