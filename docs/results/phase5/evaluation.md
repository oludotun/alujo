# Desktop model evaluation

1 January 2027 · Suite 1 · [Workflow audit](workflow-audit.md) · [Scripted evidence](evaluation-controls.jsonl) · [P5-06](../../spec/phase-05.md)

**Real local and cloud results are still open.** The framework runs the desktop assistant's actual provider adapter, [session loop](../../../desktop/src/assistant.rs), MCP catalogue, scoped grants, proposal review and journal. A terminal replaces panel input and an in-process endpoint replaces desktop IPC. All projects are synthetic. The evaluation never starts a playback device. Mix and comparison tasks render short fixtures offline.

## What the controls showed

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

## Independent review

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

For this check the launcher used a separately compiled test binary linked against cached dependencies instead of invoking a fresh Cargo build. Both profiles exercised the runner and summary writer, and attempts to reuse evidence directories were rejected. The checked-in evidence contains 16 scripted rows from the reviewed build. The revised runner rejected piped live input before creating a grant or contacting a provider. An earlier refusal control returned blocked before the first provider call, made no revision, revoked the grant and skipped the remaining tasks. No live server, model credential, cloud request or packaged UI session was used. The standard Cargo invocation and interactive provider paths still require validation.
