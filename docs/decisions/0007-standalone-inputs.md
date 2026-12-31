# 0007 Local capture with shared recording commits

Provisional for Phase 3 development, 31 December 2026

## Context

The [recording design](../spec/phase-03.md) requires gap detection, disk checkpoints and calibrated placement. The [shared engine](../../desktop/IPC.md) owns project edits and playback. The local user controls microphone access.

## Decision

Only an explicit desktop action opens input. The desktop owns capture and the optional monitor stream. Each slot of one ten-second queue holds the same frame from every armed channel on the selected device. Overflow stops the take at a common index. The writer maintains a lock, checkpoints the RF64 lengths and reports errors. Retrospective capture instead uses a bounded memory history until the user saves it.

The monitor uses an independent output callback. It snapshots optional destination inserts and excludes instruments, sidechains, bypassed effects and effects that exceed the delay or memory budgets. No delay compensation or automation runs on this path. The file writer receives the original input.

For playback at the project rate the driver publishes a consistent callback timestamp and frame through atomic fields. The reporter ignores a concurrent write or obsolete transport generation. The desktop compares the first input callback with a playback anchor within 500 ms, excluding preview and rate conversion. This uses system time across processes. The placement estimate uses the device delay alone on the output side because the packet has already passed through the graph and queue. An optional measured round trip supersedes both latency estimates. The retained loop bounds let review skip a partial first pass without truncating the source.

After review, the desktop supplies a session ID, placement and base revision to the shared engine. The engine reads the common complete prefix, stages the samples and journals the tracks, content, clips, recovery marker and origin as one edit. The original files remain in the recording directory after undo. No agent tool starts a stream.

## Consequences

A desktop crash interrupts capture. Only samples written to disk can be recovered. The input clock is independent of playback. Punch marks use the writer cursor and the reported playhead. An explicit cable sweep on the matching shared default output or a supplied return WAV measures latency. Callback scheduling, a system clock step or long-term drift can still affect placement. Main playback, input and monitor output may use different clocks.

Future synchronized overdubs need sample-clock coordination with the engine, explicit local permission to capture and a visible recording state. Verify [open checks](../results/phase3/README.md) on physical interfaces before trusting monitor timing or placement.
