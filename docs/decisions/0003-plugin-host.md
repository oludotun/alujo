# 0003 Keep plugin IPC off the device thread

Accepted for the experiment on 30 December 2026. Production library choice remains provisional.

## Context

A synchronous IPC call can exceed a callback deadline even when typical round trips are fast. The [measurements](../results/phase0/plugin-latency.csv) include one 64-frame trip over its 1,333 µs budget at 48 kHz.

## Decision

Keep each chain in a child process and exchange complete blocks with the audio callback through bounded, nonblocking storage. Prefer the direct clack-host and vst3 experiment for further latency work. Keep plughost as a comparison and a candidate for the fuller lifecycle implementation. On a missing return, continue the native bus. Test device-sized quanta and shared chain processes before promising 64-frame monitoring.

## Consequences

The direct host is tailored to two known gain examples. It does not implement a production VST3 host context, editor lifecycle, arbitrary layouts or sandboxing. The initial test used a pre-rendered native bus and killed the helper after a successful return. The [31 December live graph trial](../results/phase4/README.md) passed the [mid-call termination prerequisite](../spec/phase-00.md#before-phase-4) on Windows x64. Plugin audio continuity, arbitrary vendor plugins, hard real-time deadlines and physical output still require separate testing. Plugin audio remains D3.
