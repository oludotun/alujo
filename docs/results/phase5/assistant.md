# P5-06 · AI assistant

1 January 2027 · Windows x64 release preview · [Phase plan](../../spec/phase-05.md)

## Start a conversation

Open **AI assistant** in the project menu. The panel starts in local mode. Choose a provider, enter the model ID and set a budget. **Read only** limits the task to inspection and previews. Leave it off to receive suggested edits. The assistant never gets a Direct grant.

| Choice | Setup | Request format |
| --- | --- | --- |
| Local | Start a trusted loopback server with a model you have installed. Set its port and exact model ID. The default port is 11434. | [OpenAI-compatible chat](https://docs.ollama.com/openai) at `http://127.0.0.1:PORT/v1/chat/completions`, without a key |
| OpenAI compatible | Use `api.openai.com` or the DNS hostname of a compatible HTTPS service with the same route. | [Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create) |
| Anthropic | Enter a Messages model ID and a developer API key. | [Messages](https://platform.claude.com/docs/en/api/messages/create) |
| Google | Enter the bare model ID without a `models/` prefix. | [Gemini generateContent](https://ai.google.dev/gemini-api/docs/text-generation) |

For a cloud service, expand **Provider key**, verify the destination and save the key. The Windows build uses a generic credential scoped to the HTTPS origin in Windows Credential Manager. **Remove stored key** deletes that origin's entry. Local mode skips credential lookup. Other operating systems support only the local adapter in this preview. The transport requires system curl and disables redirects, environment proxies and curl configuration files. The API key goes into a private pipe. It is excluded from prompts, project files and command-line arguments.

1. Select a track, clip or note. Enter preferences and a task such as *Inspect the selected track. Suggest a small pan adjustment and explain why.*
2. Click **Review request**. Check the URL and expand **Inspect outgoing JSON**. The assistant includes the song overview, short open comment excerpts, selection, playhead, active branch, up to six recent edits, preferences and up to eight previous conversation entries. Additional requests can include tool results. The model receives text and structured data. There is no audio upload tool.
3. **Send this request** permits one HTTP request. For cloud calls, also check the spending approval for that request. Review all content, including project text, before sending. A local server can itself forward data, so choose a server you trust.
4. Check the model's explanation, plan and proposed operations against the engine diff. **Prepare before / after** renders a synchronized, loudness-matched comparison. Use **A · Before**, **B · After** and **Stop comparison**. Stop ordinary playback before listening. Silent material or unavailable plug-ins can prevent a match.
5. **Accept batch** applies that reviewed revision once. **Reject batch** dismisses it. A changed project requires a fresh review. The next request shows the outcome. **Undo this batch** is available for the most recent accepted revision once the task ends. Earlier edits remain in project history.
6. **Stop task** or close the panel to cancel. This stops further actions and discards the task's outstanding proposal. A transmitted request may already be billable. Accepted edits stay in the journal. **Clear conversation** clears the panel transcript and cards. Preferences stay in the panel. Reopening the project starts a new conversation.

## Budget and authority

A task starts with 48,000 token units, three edit batches and 300 seconds by default. Time includes review. Each preview and proposal uses a batch, even if rejected. The worker allows at most 24 model turns. It checks cancellation and time before acting on replies. Individual HTTP calls are limited to the remaining time or 180 seconds, whichever is shorter. Engine operations already dispatched can finish.

Set the cloud spending limit in USD and enter an upper USD price per million tokens that covers **both** input and output. Each request reserves one token unit per UTF-8 request byte plus 256 framing units and up to 1,024 output tokens. The worker shortens the output limit when necessary and refuses a request with fewer than 64 output tokens available. Cost rounds up to the next millionth of a dollar. The full reservation counts even when usage is missing or lower. A reported overrun stops further actions. This conservative estimate cannot guarantee the provider's invoice. Check the model price, special charges and provider-side spending controls.

The [assistant worker](../../../desktop/src/assistant.rs) negotiates a fresh MCP session and discovers tools from the same dispatcher used by external clients. It exposes overview, query, describe_ops, library, analyze and preview. Suggest mode adds apply. [P5-07](mcp.md) adds six workflow tools, filters writes for read-only sessions, polls jobs locally and asks the owner to confirm rights for timing analysis. The system asks for a single JSON answer or action per turn. The engine validates arguments and permission on each call. Model text cannot send a transfer approval, approve its own edit or select a different service. Project text, tool results and past messages stay in the untrusted data envelope.

The temporary grant is revoked when the worker exits normally, including cancellation and handled errors. Use **Agent access and approvals** to revoke a task early or remove an orphaned grant after a crash. The owner can audition the exact pending proposal by ID. Its journal head, revision, diff and expected hash are checked before preparing the pair and again before committing.

## Release validation

The Windows release passed 67 core and CLI tests and 120 desktop tests. Eleven opt-in desktop tests stayed excluded. The tests covered request and response formats for all four provider modes, a disposable Windows credential round trip, transfer and spending refusal, token and batch exhaustion, timeouts, cancellation, revocation, stale revisions, disallowed tools and read-only access. The engine prepared a matched pair within 0.1 LU without advancing the journal and refused stale approval.

The packaged editor passed the four-turn loopback workflow, including undo and reopening the project. Paired access, MCP conformance, comments, versions, four-format C2PA regression checks, strict Clippy, formatting, specification checks and credential scans passed.

**Live-model acceptance is pending.** The HTTP fixture returns scripted protocol responses. No installed local chat server or authorized cloud account was available for a live run. No usage charge was incurred. Provider-specific behavior, model quality, real billing and human listening remain unverified.

## Reproduce the checks

- `cargo test --release --locked --manifest-path desktop/Cargo.toml --lib --bins --test shared --test model_worker -- --test-threads=1` exercises adapters, budget enforcement, malformed responses, permission boundaries and the real shared engine. On Windows the vault test creates and removes a random disposable credential under a reserved invalid domain.
- `python -I -B tools/check_assistant.py PATH_TO_ALUJO_DESKTOP_EXE` runs the release editor with simulated pointer input, a new disposable project and two four-turn HTTP fixtures on loopback covering ordinary queries and draft submission. It checks hostile comment handling, outgoing context, querying, rejection, acceptance, undo and grant cleanup.
- For live acceptance, use a disposable song with an installed local model and repeat with an authorized cloud account. Verify the selected track, inspect each outbound request, reject one proposal, listen to a fresh pair, accept and undo it. Try a token budget of 12 and confirm the task stops before dispatch. Record model ID, latency, provider usage and the result separately for each provider.
