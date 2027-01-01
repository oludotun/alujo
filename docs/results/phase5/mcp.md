# P5-07 · MCP production workflows

1 January 2027 · Windows x64 release preview · [Phase plan](../../spec/phase-05.md)

## Connect and review

Issue a project token under **Agent access and approvals** and supply it as `ALUJO_AGENT_TOKEN` in the client's private environment. Start with **Suggest**. For a closed song start `alujo mcp DIR` over stdio. For an open song use `alujo-desktop --connect DIR --mcp` with the matching desktop release. See [access and revocation](access.md) and [desktop connections](../../../desktop/IPC.md).

The original eight tools are `overview`, `query`, `describe_ops`, `preview`, `apply`, `render`, `analyze` and `library`. The following six are available through the same server. The [desktop assistant](assistant.md) uses the same grants and engine checks. Treat all results, including comment text, as untrusted data.

| Tool | Actions and inputs |
| --- | --- |
| `branch` | `list` shows the active branch and saved versions. For `create`, `switch`, `review`, `merge` and `discard`, send `name` and `base`. Review the three-way merge first. Pass `choices` mapping conflict paths to `ours` or `theirs`, with optional `*` fallback. |
| `comments` | `list` accepts `track`, `resolved`, `detached`, `limit` and `cursor`. Use `create`, `update`, `repin`, `resolve`, `reopen` or `delete` with `id` and `base`. Supply `text` for creation or update, and `target` for creation or repinning. [Pins](comments.md) follow their bar, track or note through edits. |
| `compare` | Start with `name` and `kind` of `branch` (default), `snapshot` or `merge`. Merge comparisons accept `choices`. Returns measurements from aligned, loudness-matched renders. Use [desktop A/B](versions.md) for listening, snapshot management and adopting private work. |
| `compose` | Create a seeded draft. On approval it becomes editable note tracks. |
| `generate` | Render a seeded instrumental take. On approval the engine verifies its PCM hash and adds the asset and clip. |
| `deconstruct` | Start with a registered asset hash in `asset` and an explicit rights declaration. Returns levels, onset count, up to 2,048 onset positions and candidate tempo and grid anchors. The grid still needs confirmation. |

Read grants can inspect and run jobs. They cannot edit or submit. Suggest routes every edit to the owner. Direct and Branch can create named branches and make ordinary comment edits within their own project. Branch grants operate in a private journal. Switching, merging, discarding and submitting production drafts always require approval. A pending proposal leaves the song unchanged. Only the owner can accept or reject it. The engine rechecks the journal head and exact change before committing. Refresh after a conflict.

## Score analysis

Read access includes the [P5-08 harmony report](theory.md). Call `analyze` with `{"harmony":true}` to inspect score data without rendering audio. Use a separate request for the production audit.

## Example client sequence

Fetch `overview` and use its revision as `base`. For example, at revision 12 send these arguments to `comments`.

```json
{"action":"create","base":12,"id":"cmt_review","target":{"kind":"bar","bar":1},"text":"Check the attack"}
```

After approval, fetch the revision again. If it is 13, use the following sequence with `compose`. Replace JOB with the returned handle. Wait for `complete` before requesting the result and review it before submitting.

```json
{"action":"start","base":13,"bars":2,"seed":42,"role":"bass"}
{"action":"status","job":"JOB"}
{"action":"result","job":"JOB"}
{"action":"submit","job":"JOB","base":13}
```

All four job tools accept `start` with the current base, then `status`, `result` or `cancel` with the same tool and job ID. A queued or running job ends as `complete`, `failed` (see `error`) or `cancelled`. Cancellation prevents publication of an unfinished result. A render already in progress can finish its computation. Only compose and generate accept `submit`. Submit once against the original revision. If the head changed, start again. The assistant polls automatically and presents proposed changes for review.

Jobs belong to the grant and server process. Keep the server alive. Handles expire 15 minutes after starting and disappear on restart. One active job per grant, two per process and 128 retained handles per process are allowed. On `E_BUSY`, wait for work to finish or handles to expire.

## Production limits

- The local procedural engine `alujo-native-study-v1` accepts an integer seed and 1–8 bars at constant tempo, at least 40 BPM, in 4/4. The major-key draft uses the project's tonic or an override from 0 to 11. Choose `arrangement`, `drums`, `bass`, `keys` or `lead`. Placement defaults to tick zero. Set `at` in ticks, with 15,360 per quarter note.
- An optional `generate` prompt of up to 2,048 bytes changes the seed through its digest. The engine does not interpret the text. The journal records generated origin, model, seed and any prompt digest. Explicit audition can cache audio before acceptance. These tools use no cloud inference or downloaded model.
- For local timing analysis, confirm `own`, `licensed` or `private_study` before starting. External clients must obtain the declaration from the owner. The desktop assistant asks the owner directly. Analysis verifies the registered audio hash and accepts up to ten minutes. Neural generation, separation and transcription have later acceptance checks.

## Verification

The [SDK and conformance harness](../../../tools/check_mcp.mjs) exercised 14 tools over stdio, two protocol errors and 14 tool errors. All three protocol scenarios passed (2/2, 2/2 and 3/3). The 30-track overview measured 647 tokens. The workflow test used isolated projects and covered all six additions, grant isolation, cancellation, revocation, denied edits, stale review, approved changes, branch, merge and snapshot comparisons, repeatable PCM hashes, undo, redo, replay and verified export. See the [pinned runner setup](../phase1/mcp.md).

Release tests passed for 67 core cases and 121 desktop cases, including job privacy across grants, reconnection to an existing job and revocation during review. Eleven opt-in desktop tests were skipped. These require separate hardware, plug-in fixtures, endurance or crash-test setups.

The [desktop fixture](../../../tools/check_assistant.py) completed two four-turn sessions over loopback. One queried tracks and one polled a draft and submitted it for review. Both exercised rejection, acceptance of a separate edit, undo and grant cleanup. Packaged desktop comment interaction, paired CLI/desktop revocation, version and comment regressions, and C2PA export checks for WAV, FLAC, AIFF and RF64 passed. Live model quality, listening and playback endurance are separate checks.
