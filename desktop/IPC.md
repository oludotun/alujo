# Desktop project sharing

Open the song in Alujo. Each project gets one engine process. A second
desktop window opening the same folder joins the existing engine. Agents
can join from a terminal using the same executable.

## Project credentials

Both scripting and MCP require a project token. In the project menu choose **Agent access and approvals**, then issue a token. Pass the secret as `ALUJO_AGENT_TOKEN` only to the client process that runs the stdio server or bridge. Never put it in prompts, tool parameters or project files. Tokens are checked in the engine on each operation. See [levels, CLI examples and limitations](../docs/results/phase5/access.md).

## Connected MCP

Configure a stdio client with the absolute path to the desktop executable
as its command. Pass three arguments, in order, `--connect`, the project
directory and `--mcp`. For a paired CLI and desktop installation, running
`alujo mcp DIR --connect` starts that same sibling executable. The CLI
does not search the song folder for a program to run.

The MCP session exposes [14 tools](../docs/results/phase5/mcp.md) and validates every tool
call before dispatch. Preview and apply use the current journal owner
and use the authenticated author `agent:<grant ID>`. Render and analysis
occupy the engine request queue while running, so large jobs can delay
other clients. After an engine restart the UI reconnects automatically.
Start a new MCP session to reconnect an external agent.

The four job tools compute on snapshots outside the request queue. Handles
belong to the current engine process and grant. Reconnect with the same
grant to retrieve a result while the engine remains alive. A restart drops
outstanding jobs. Accepted edits and pending proposals survive through
the journal and owner registry respectively.

## Direct scripting

```powershell
$project = 'D:\Music\First beat'
$engine = '.\desktop\target\release\alujo-desktop.exe'
@(
  '{"method":"summary"}'
  '{"method":"history","params":{"author":"desktop","limit":10}}'
  '{"author":"arranger","ops":[{"op":"marker.create","value":{"name":"Try a fill","at":61440}}]}'
) | & $engine --connect $project
```

The third request proposes a marker with Suggest or adds it with Direct. Omit it for Read. This example assumes the bridge inherits a valid token.
Input is one UTF-8 JSON object or operation array per line. Every line gets
one response with a result or error object. The bridge exits at EOF. It
connects only to an already running engine. Standalone CLI commands and
`alujo mcp DIR` still acquire their own project lock.

A batch accepts an optional author (ignored), optional numeric base
revision and required ops array. Omitted base means the latest revision
when the engine receives the message. Read the revision first and pass it
back as base when an edit depends on what you saw. The engine stamps the grant ID in history. A result with
`status: pending_approval` has committed nothing. A committed result
includes the new revision and hash. Store validates and
syncs the whole batch before acknowledgement. On E_CONFLICT read history
and resolve the implicated fields. When a connection dies mid-commit,
inspect history before retrying. The first attempt may have succeeded.

While playing, the engine can audition an authorized Direct or desktop batch as soon as
the complete record is written, in parallel with the storage flush. The
engine keeps the original project and withholds the reply and replica
changes until the flush succeeds. If the flush fails, the engine resubmits
the last committed project. A brief preview can therefore be heard even
when a storage error ultimately rejects an edit. Only the successful reply
confirms durability.

Branch tokens can use preview and apply on their branch. Use MCP for branch queries. Subscription and history methods expose the main project and require a non-Branch token. Checkpoint and the limited playback controls require Direct. File import, take commit, restore and review are private desktop actions.

| Bridge method | Parameters | Result |
|---|---|---|
| summary | none | revision, project_hash and warnings |
| subscribe | none | project, revision, hash, history, warnings, engine pid and optional meter mapping nonce |
| sync | revision | up to 128 ordered batches since that revision, head revision and live status |
| history | optional author, after revision and limit | chronological history after the cursor, filtered by exact author, up to 1,000 items |
| preview | a batch object | dry-run diff with no commit |
| apply | a batch object | same as a bare batch, subject to review |
| checkpoint | none | snapshot and current summary |
| transport | op and parameters | enqueue transport commands, e.g. play, pause or stop. Inspect status for device failures. |

Use the version.name operation to label a revision. Restoring preserves
the version directory and previous journal entries. Old takes stay
accessible. Every normal edit and restoration is undoable. The desktop
keeps the drag's original base revision through pointer release. Choosing
Keep mine resubmits those operations at the revision that reported the
conflict. A further overlap can conflict again. Choosing Keep theirs drops
the pending request.

## Desktop recording

Playback status may include `callback_anchor` as a pair of Unix nanoseconds and the corresponding project frame. With repeat enabled, `cycle` contains the start and exclusive end frames. These local estimates are optional. A client should ignore absent, stale, preview or mismatched-rate observations.

The desktop submits `record.commit` with a session ID, base revision and placement parameters. There is no microphone start command on the bridge. The engine accepts a completed or interrupted session under the open project's recording directory, checks the writer lock and reads the channels through their common complete frame. It stages PCM chunks before writing one desktop journal entry. A stale base or an origin already in the project rejects the request. Undo removes the project changes and leaves the original take available. As with large imports, staging can delay other requests.

## Process boundary

The engine acquires the journal lock before creating the listener. On
Windows it creates an owner-only named pipe with a fresh name, publishes
the endpoint under the user's local app data and the client checks the
server PID. On Unix it uses a filesystem socket under a mode 0700
directory owned by the effective user. Linux prefers a private XDG_RUNTIME_DIR and checks ownership and mode before using it. The private native socket trusts the owner account. Expose only the token-checked stdio entry points to agents. There is no TCP server.

The bridge wraps requests in JSON-RPC 2.0 with integer IDs. Each message
starts with the UTF-8 payload length as a little-endian u32. The maximum
is 128 MiB per message. The receiver grows its buffer as payload bytes arrive. The initial hello call negotiates version 2. Use matching engine and client builds.
Subscriptions use a revision cursor. Apply each batch's ordered changes
and verify its before values. Compare the Project hash at least every 100
batches. On missing batches, wrong preconditions or a mismatched hash,
discard the mirror and subscribe again. The initial snapshot is checked
too.

The engine publishes up to 60 reports per second independently of client requests.
Subscribe returns a fresh mapping nonce per engine instance. An old Windows
reader can keep its mapping open during restart without blocking a new writer.
Ring version 2 stores the revision, playhead tick, per-channel peaks, maximum,
RMS and load in three rotating frames. Tracks follow sorted ID order with
Master last. The reader checks the sequence on both sides of the atomic
loads and drops incomplete or obsolete frames. Changes to the journal and
transport still use reliable RPC.

With a mapping the desktop reads locally every 16 ms and syncs over the
socket every 80 ms or immediately after an action. Scripts can omit
`meter_ring` for complete replies. Without a mapping the desktop uses
socket reports. Projects with more than 4,096 slots get inline meters.
Array changes use decimal indices and structural edits can carry an
`@splice` operation. Apply them in order and verify the replaced values.

If the engine exits, the desktop reconnects or starts it again and
re-subscribes. The engine checkpoints and exits once the last client
has been absent for the grace period. Set it in F10 from zero to 60
seconds. The default is two seconds. The most recent setting sent by
an attached window applies to the shared engine.

## Reproduction

```powershell
cargo test --manifest-path desktop/Cargo.toml --release --lib shared -- --nocapture
cargo test --manifest-path desktop/Cargo.toml --release --test shared -- --nocapture
```

The release replica test checks one million serialised level deltas
against a separately updated project, including 10,000 periodic hashes.
It measures the replica algorithm in memory. The integration tests start
the actual executable, kill an engine, test recovery and verify 1,000 edits
through the desktop client plus 1,000 from the agent process against a
second replica and full disk replay. The UI edits are scripted via the
desktop client API. No pointer input is simulated.
