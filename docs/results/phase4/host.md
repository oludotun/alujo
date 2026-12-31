# First isolated CLAP host

31 December 2026 · HP ZBook Fury 16 G9 · Windows x64 release · [Build and reproduce](../../../plugins/README.md) · [Phase 4 plan](../../spec/phase-04.md)

**Development milestone.** The new helper and its separate engine-side bridge can process a chain of CLAP effects. This initial milestone preceded the [desktop insert and Windows VST3 checks](desktop.md). The [800 previous mid-call terminations](README.md) tested the two lab hosts. This report covers a separate executable.

## Fresh results

| Check | Observation |
| --- | --- |
| Protocol | 50,000 deterministic word mutations in each direction and explicit malformed header, size, event and sample cases. No process failure. The largest synthetic round trip returned all 64 × 4,096 samples and 256 parameter events exactly. |
| Lifecycle | The pinned CLAP example loaded, ran and closed in chains of 1, 2, 10 and 100 instances. Each chain rendered 16 stereo blocks compared sample by sample. Wrong IDs and bus layouts were rejected. Clean exit does not establish long-term leak freedom. |
| Failure handling | A synthetic helper stalled during startup, returned late, exited abruptly and produced nonfinite audio in separate trials. Checked fade, discarded late reply, suspension after eight misses, restart limit and manual recovery. A disposable Windows parent exited without running destructors while its helper was stuck. The private job closed and the helper exited within the two-second assertion. |
| Buffered delivery | The allocation counter recorded zero caller allocations in the exercised return, miss and suspension paths. Direct and one-period buffered order passed. |
| Real stalled plugin | An instrumented CLAP gain entered its sample loop and blocked. A separate helper returned correct audio throughout eight misses and after restart. A second test rendered 48,000 native frames in 480-frame chunks while the plugin was stalled. The PCM hash matched the independent 64-frame scalar render. This was an in-memory scheduling test without a physical output device. |
| Build checks | Release tests and four opt-in CLAP tests passed. Rustfmt, Windows and Linux musl Clippy, and offline cargo-deny checks passed with the local advisory database. The Linux bridge test executables cross-compiled. Two attempts to start Ubuntu under WSL timed out before the tests ran. Linux and macOS runtime results remain open. |

### Automation finding

The original pinned Clack gain example reapplies each automation batch to its entire buffer. With gain 0.5 at frame 17 and 0.25 at frame 31, it returned 0.125 times the input at frame zero. We retained the original for block-boundary tests. A [separate fixture](../../../plugins/fixture.py) restricts the sample loop to the event batch's sample bounds. Exact stereo checks passed at both nonzero offsets, including two events on one instance and events addressed to different stages. The host performs no special-case correction for this plugin.

## Timing

The [raw measurements](host-timing.jsonl) contain 16 runs of 2,000 measured blocks each after 16 warm-up blocks. Each row used a fresh helper with repeated copies of the original light unity-gain fixture. Calls were issued back to back at a nominal 48 kHz. All 32,000 measured blocks preserved the input. No measured round trip exceeded its nominal period. Times cover the entire worker call, including IPC and all instances in the chain.

| Frames | Period | Worst p99 across chain lengths | Slowest individual call |
|---:|---:|---:|---:|
| 64 | 1.333 ms | 0.0803 ms | 0.2868 ms |
| 128 | 2.667 ms | 0.1345 ms | 0.4677 ms |
| 480 | 10.000 ms | 0.1985 ms | 0.5744 ms |
| 512 | 10.667 ms | 0.1573 ms | 0.4605 ms |

The long playback and recording tests continued on their existing binaries. The measurements exclude the desktop, a real device deadline, heavy instruments, concurrent third-party chains and any guarantee against rare scheduling stalls.

| Artifact | SHA-256 |
| --- | --- |
| Host | `430121377abace368b2e9f73ce3ecd9d00b7e900e4320c9c15f4890db09f1d0f` |
| Probe | `63ad40c1263fc05c9fca39f68c6e168bfb90931c0d316b11f16556dab4f8f79f` |
| Original gain | `9649c3eb08c87cfd9701d044021d514a9c36c64c5e13c89f780274210b148696` |
| Offset-aware gain | `44134403a4cebda87832a434725d5ff63194d662c217c9f7b0c92b72f45177a4` |

## Remaining work

- **P4-01** needs native Linux and macOS runs, expanded fuzzing and a separate control socket for live reconfiguration. The initial protocol uses the shared slots for startup, status and audio.
- **P4-02** supports explicit chains in dedicated processes. Automatic grouping by plugin type, instance and maker, window integration, and leak measurements remain open.
- **P4-03** has a worker, a nonblocking device endpoint and reported latency. Desktop routing, compensation, state checkpoints, restart UI and the hour-long crash trial remain open.
- **P4-04** supports one matching float32 audio bus pair and global parameter events. Instruments, note events, further extensions and third-party compatibility testing remain open. VST3 and Audio Units have no production implementation yet.
- Project persistence, scanning, blocklisting, reproducibility, freezing and verified export remain separate work. The new CLI is a standalone probe. The main CLI and MCP expose no plugin loading operation.
