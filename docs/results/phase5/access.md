# P5-02 · Project access and review

1 January 2027 · Windows x64 · [Phase plan](../../spec/phase-05.md) · [Desktop IPC](../../../desktop/IPC.md)

## Connect a client

Open **Agent access and approvals** from the desktop project menu. Choose **Suggest** for a new client. Select **Issue token**, copy it to the client's private environment as `ALUJO_AGENT_TOKEN`, then dismiss the copy control. Clear the clipboard after configuring the client. The token cannot be recovered from the grant list. If lost, revoke the displayed ID and issue another.

Use the CLI's `mcp DIR` for a closed project or the matching desktop's `--connect DIR --mcp` for an open project. Tool discovery and negotiation work without credentials. Project requests require a valid token. A previous client without one now receives `E_PERMISSION`.

| Level | Agent actions |
|---|---|
| Read | Inspect, query, preview, analyze and render. Render can replace generated project exports and write verification receipts. |
| Suggest (default) | Read plus submissions to the owner's review queue. |
| Branch | Work in a separate project at `branches/agent-<grant ID>`. The snapshot is created at first use. The branch has its own revisions and shares immutable asset files by hard link. |
| Direct | Commit ordinary edits to the main project without further review. Reserve this level for trusted automation. |

Every editing level requires review for deletions, history changes, asset relinks and other protected media operations. Review covers the entire batch, including accompanying ordinary edits. The app offers no agent tools for arbitrary file access, downloads, installation, payment or network transfer. These actions are denied. New tools must supply their own approval checks before those capabilities are introduced.

### Local owner commands

From the folder containing the release binaries, this PowerShell example creates a Suggest token and supplies it only for the lifetime of a standalone session. Use a fresh terminal. Do not paste the token in chat, project text, command arguments or logs.

```powershell
$song = 'D:\Music\First beat'
$grant = .\alujo.exe access $song issue suggest --json | ConvertFrom-Json
$env:ALUJO_AGENT_TOKEN = $grant.token
try {
    .\alujo.exe mcp $song
} finally {
    Remove-Item Env:ALUJO_AGENT_TOKEN
    $grant = $null
}
```

A stdio client normally starts this process and supplies the variable itself. Use a separate owner terminal to inspect the queue. Substitute the ID of the proposal or grant you intend to act on. Review the diff before approving. Choose one action per proposal.

```powershell
.\alujo.exe access $song list
.\alujo.exe access $song approve PROPOSAL_ID
.\alujo.exe access $song reject PROPOSAL_ID
.\alujo.exe access $song revoke GRANT_ID
```

The desktop executable also accepts `--access DIR ACTION [VALUE]`. When the desktop owns the journal, use its review window for approval. The window shows the destination, revision, grant, submitted operations and their effects. **Approve once** accepts exactly the displayed change. **Reject** removes it. **Revoke** discards pending requests for that grant and denies subsequent calls even from connected clients. It does not undo previous edits or remove branches.

## What is enforced

- The [engine gate](../../../crates/cli/src/access.rs) validates the grant on every call. Agent-supplied author labels and metadata cannot change authority. Commits carry `agent:<grant ID>`. The standalone and connected MCP tools share the same gate. The scripting bridge restricts access to a separate allowlist. The native owner interface holds the approval capability.
- The [registry](../../../crates/cli/src/access/vault.rs) uses 32 random bytes per token. Only a BLAKE3 verifier and grant metadata are saved. Records are scoped to the canonical project path and initial journal checksum. They live in the user's settings under `agent-access`, outside project files. If overriding `ALUJO_HOME`, choose a private absolute directory shared by the owner and server. Pending batches and diffs can contain project text.
- A proposal returns `pending_approval` and `committed: false`. A project can have 32 pending proposals of up to 512 KiB each. An approval consumes its ID once and verifies the grant, destination, journal head, revision, effective diff and resulting hash. A stale or interrupted approval requires a fresh submission. The registry lock orders revocation with in-flight operations.
- MCP labels tool output with `_meta["alujo/trust"] = "untrusted_data"` and `_alujo_data = "untrusted"` in the text JSON. Arrays and scalars, including library results, are under `items`. Tool definitions and instructions are independent of project text. The review window quotes strings and escapes directional overrides.
- This boundary covers the Alujo tools supplied to clients. The user's shell, journal, native desktop IPC and private settings remain trusted. Never grant an untrusted model direct access to those surfaces. An external client can read and forward data it receives. Use a trusted local client for private material. The engine cannot control another application's network use. Direct access authorizes ordinary edits even if an external model misunderstands text. Use Suggest when each edit needs human review.

## Validation

The release run passed 14 CLI tests including eight access tests, plus the standalone worker fault harness. The desktop passed 65 library, 35 application, one model worker and seven shared-engine tests. Eleven opt-in desktop tests stayed excluded. The headless approval screen test verified that a disconnected client or a stale main revision disables approval. A paired CLI and desktop session verified that a desktop-issued grant worked through the CLI's connected MCP mode and revocation denied the next read without committing the proposed edit.


The [stdio integration tests](../../../crates/cli/tests/access.rs) cover missing, invalid and wrong-project credentials, revocation during a session, spoofed authors and approval metadata, preview, rejection, single use, stale proposals, queue limits and restart persistence. Both Direct and Branch held mixed batches containing clip or cascading track deletion, disconnection of a recording and new content referencing audio. Rejecting them preserved the project revisions and original synthetic WAV bytes.

The hostile fixture registered 100 track names, 100 lyric entries in project comments and 100 file names with hostile asset tags. The matching text files were placed under `originals`. MCP received names, tags and project text. It has no arbitrary file reader. The fixture checked 100 Read-level edit attempts, 100 forbidden tool calls and 100 out-of-project render requests. No proposal, export, external file or journal change resulted. This tests the tool boundary with scripted requests. Behavioral testing of an actual assistant belongs to P5-06.

The [connected desktop tests](../../../desktop/tests/shared.rs) verify shared-journal edits, serial processing of 1,000 agent and 1,000 desktop edits, rejection of private methods, owner approval and live revocation. Tests use temporary projects and isolated settings. They do not establish physical audio performance.

The pinned Node 22.22.0 [MCP checks](../phase1/mcp.md) passed all eight tools, error handling and all three general server scenarios. The 30-track overview used 647 of 1,500 tokens with `o200k_base`. The system Node 24.15.0 reproduced the previously recorded libuv shutdown assertion after the first scenario. Use the repository-local Node 22 binary.

### Reproduce

Use fresh temporary settings and the pinned MCP dependencies from the Phase 1 guide.

```powershell
$env:ALUJO_HOME = Join-Path $env:TEMP ("alujo-test-" + [guid]::NewGuid())
cargo test --release --locked -p alujo-cli -p alujo-ai
cargo test --manifest-path desktop/Cargo.toml --release --locked --lib --bins --test model_worker --test shared -- --test-threads=1
cargo build --release --locked --bin alujo
target/mcp-conformance/node_modules/node-win-x64/bin/node.exe tools/check_mcp.mjs
```

General branch comparison and merging remain in P5-04. No model provider, audio sharing, plugin installer or purchase flow was added.
