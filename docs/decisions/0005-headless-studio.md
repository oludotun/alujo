# 0005 Verify a headless project from its journal and decoded outputs

Implemented on 30 December 2026.

## Context

A Phase 0 render proved the identity of a fixed graph. The [Phase 1 gate](../spec/phase-01.md#gate-procedure) needs independently edited songs to survive a move between operating systems. Import tools, models and original input devices may be unavailable on the receiving machine.

## Decision

Place project editing and the offline graph in the dual-licensed studio crate. Keep filesystem, codec and JSON work outside the live callback. The GPL CLI exposes the same edit path to shell commands and a project-scoped stdio MCP server.

Use one versioned operation catalogue with derived record schemas. Log the resolved operations and their checked forward and inverse values. Reconstruct from a blank project using the recorded changes. Check each transition against the journal chain and expected project hash. This avoids calling an importer or reinterpreting note text during replay. The snapshot is a cache refreshed on every commit. A single process holds an exclusive lock for an individual command or tool call. A competing writer gets `E_BUSY`. Persistent multi-client subscriptions belong to the desktop phase.

Hash stored PCM and verify each decoded output against an exact render, including seeded integer conversion. The receipt covers the current journal head, render settings, measured result and output list. Verification requires the matching project and exports. It checks consistency and cannot establish who wrote the files. The study receipt in CI was produced on Windows. Its deterministic test song lets other runners regenerate the journal and audio without distributing large WAV files.

Use native readers for WAV, RF64, AIFF, SMF, SFZ and SF2. The initial build used external FFmpeg. The [native codec revision](../results/phase1/codecs.md) moved compressed import and FLAC export into the product. Only optional comparison tests still invoke FFmpeg. Pin serde, serde_json with float round trips, schemars and their derive dependencies in the product lockfile. The [independent meter](../../tests/audio-reference) has a separate lockfile so its arithmetic cannot enter the render path.

## Consequences

The studio supports stereo, in-memory processing. Large projects are subject to the [graph budgets](../spec/phase-01-engine.md). Operations use private copies and conservative full-project invalidation. Snapshots and journal scans trade speed on long histories for simpler recovery. Per-user PCM caching can use hard links. Treat those files as immutable and use `collect` before external editing or distribution. Exact verification depends on the same engine and compatible stored inputs. Keep a copy of each revision and export to retain a verifiable historical result.

The [measurements](../results/phase1/README.md) cover the named fixtures. Third-party plugin reproducibility, real-time playback of arbitrary editor projects and desktop latency remain outside this decision.
