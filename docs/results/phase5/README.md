# Phase 5 progress

**Feature work paused after P5-08 on 1 January 2027.** See the [playback stability investigation](../phase2/playback-stability.md). The assistant has been tested with scripted HTTP replies. The procedural generator uses the prompt digest to vary a seed. Live model inference, interpretation of musical requests and listener evaluation remain open.

The [workflow completeness audit](workflow-completeness.md) found gaps in section editing, note coordinates, automation visibility, selection context and the cost of operation discovery. The [workflow fixes](workflow-fixes.md) cover all five and repeat the routing experiment at the default cap.

The [LLM workflow audit](workflow-audit.md) maps the 14 MCP tools to the desktop assistant, identifies handoffs and defines the first real-model evaluation. [Recovery and project context](workflow-audit.md#recovery-and-project-context) now have a scripted 50-track regression test using the actual approval gate. The desktop allows one bounded correction and keeps complete records on large result pages.

The [desktop model evaluation](evaluation.md) has eight repeatable tasks with owner review. After compacting tool and analysis context, scripted replies passed all eight at the unchanged 48,000-unit default. The [matched comparison](evaluation.md#request-size-and-budget) used 23.3% fewer reserved units. Both real-provider trials remain open.

## Phase 5A · Local model worker

[P5-08 music theory](theory.md) starts Phase 5B with the shared scale and chord library, voice leading, instrument ranges and score analysis.

[P5-07 MCP workflows](mcp.md) covers the expanded tool catalogue, long jobs, approvals and the limits of the native production engines.

[P5-06 AI assistant](assistant.md) covers provider setup, project context, per-request consent, edit review and budget limits.

[P5-05 contextual comments](comments.md) covers pinning feedback, navigating to an edited target and recovering a detached comment.

[P5-04 branches and mixer snapshots](versions.md) covers merging, blind A/B listening and selective mixer recall.

[P5-03 audio provenance and C2PA](provenance.md) covers clip tracing, export disclosures, optional signing and verification.

31 December 2026 · Windows x64 · [Phase plan](../../spec/phase-05.md) · [Desktop guide](../../../desktop/README.md#check-the-local-model-worker)

**P5-01 has started.** The desktop and CLI now share a [Rust queue](../../../crates/ai/src/queue.rs) and a deterministic test worker. The only registered job returns a small synthetic vector for a supplied input digest and seed. It exercises the transport without interpreting music, editing a project or contacting a provider. No weights, training data, API key, Python environment, GPU or audio device are needed.

## Try the release CLI

Run from the repository root in PowerShell. The first command builds the CLI. Inspect the worker description and terms before proceeding.

```powershell
cargo build --locked --release -p alujo-cli --bin alujo
$cli = "target/release/alujo.exe"
$model = (& $cli models --json | ConvertFrom-Json).models[0]
$model.manifest | Format-List
```

If you accept the displayed terms, submit twice to the same fresh cache directory.

```powershell
$cache = Join-Path $env:TEMP "alujo-worker-$([guid]::NewGuid())"
& $cli worker-check $cache --accept-licence $model.id --seed 42 --json
& $cli worker-check $cache --accept-licence $model.id --seed 42 --json
```

Expect identical keys and output digests, with `reused` false then true. Change the seed to get a different key. The cache directory is supplied explicitly. It is independent of the song journal and replay.

## Job lifecycle

1. **Review.** The [manifest](../../../crates/ai/src/lib.rs) includes job, version, weights, licence, commercial-use status, training data, devices and required model memory. The queue requires the reviewed manifest digest even on cache hits. Desktop approval is session-local.
2. **Queue.** Each manager runs one job at a time with room for 16 waiting requests. The desktop shows progress, queued jobs and recent results. A new playback or disk dropout pauses work at the next step even with the panel closed. Resume is explicit. The audio callback has no worker dependency.
3. **Run.** For a cache miss, the parent starts its own executable in [worker mode](../../../crates/ai/src/process.rs). This first transport uses private inherited pipes and length-prefixed JSON-RPC 2.0 messages, limited to 4 KiB. The version and manifest must match. A job advances through submit, progress and result requests. Five seconds without a reply fails the request. Cancellation closes the session and reaps its own child, including a stalled one.
4. **Publish.** The key covers the complete manifest, input digest, settings and seed. The parent verifies the fixture bytes and output digest and requires a clean worker exit. It [publishes](../../../crates/ai/src/cache.rs) the object under its digest, then atomically writes the job receipt. A cancellation accepted before saving prevents publication. The queue checks both receipt and bytes on every reuse. Missing or corrupt data triggers a fresh run.

## Scope and next work

Jobs in progress are session-local. A restart retains verified results only. The fixture uses no model memory. Real model registration, weight installation and verification, GPU admission and memory checks, persistent services and cross-process scheduling remain open. The current child is fixed by the application and has ordinary user permissions. Project data cannot select an executable. [P5-02 checks and usage](access.md) cover agent permissions, revocation, approvals and hostile-content tests. No assistant, provider or song separation is enabled here.

## Windows release results

The default x64 build used WASAPI support without ASIO. All worker checks ran headlessly without opening a device or a real user project. Tests used separate build, settings and cache directories.

| Check | Result |
|---|---|
| Worker failure and recovery | The standalone fault harness passed. Cancelled, crashed, hung, out-of-memory, malformed and invalid-result jobs published no receipt. Subsequent jobs completed, corrupt cache entries were repaired and a fresh queue reused the verified result. |
| CLI and MCP | Six tests passed, including the three existing MCP tests, the probe and unknown-command tests, and the new cross-process consent and reuse check. |
| Desktop | 65 library tests, 34 application tests and the desktop worker protocol test passed. Eleven opt-in tests were excluded. The headless UI checks covered the licence control and automatic pause on injected dropout counters. |
| Preview interoperability | The CLI and desktop worker returned identical responses to a 23-message exchange, including all 20 progress steps. The desktop executable also accepted cancellation and rejected a stale model ID. |
| Repeatability | Two CLI invocations with seed 42 returned the same output digest, `44dcf1a9292c8c629496e41664912f2856e09d91b4cd746fa3a6043a8d0fea78`. The second was a cache hit. |

These checks cover the synthetic worker. They do not measure real inference, model memory use or physical playback continuity.

## Reproduce the checks

```powershell
cargo test --locked --release -p alujo-ai -p alujo-cli
cargo test --locked --release --manifest-path desktop/Cargo.toml --lib --bins --test model_worker
```

The [fault peer](../../../crates/ai/tests/worker.rs) is a test-only executable. Out-of-memory and crash cases use explicit error replies and process exits. They do not exhaust system memory. The [CLI test](../../../crates/cli/tests/worker.rs) and [desktop worker test](../../../desktop/tests/model_worker.rs) exercise the actual entry points.
