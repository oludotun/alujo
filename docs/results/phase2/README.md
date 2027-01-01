# Phase 2 desktop preview

30 December 2026 · [Plan](../../spec/phase-02.md) · [Run Alujo](../../../desktop/README.md) · [Hands-on checks](sessions.md)

**Deferred pending hardware.** When a physical MPE controller is connected, repeat P2-12 with independent per-note expression and compare live edits with the export. Repeat performance tests on the reference laptop when available. The [project plan](../../02-implementation-plan.md#7-phases) allows development to continue.

**Playback update, 1 January 2027.** [Four eight-hour runs and the stability retest](playback-stability.md) supersede the early measurements below. The latest historical run had 90 underruns. The 128-frame requirement remains open.

**Acceptance remains open.** The editor runs on the HP ZBook Fury 16 G9. The [selected design](../../decisions/0006-graphite.md) combines the Option A Playlist and floating Channel rack with Graphite colours. Press **Alt+I** to show the selection Inspector. Drag its left edge to resize it. Its visibility and width persist separately from songs. The 8-core, 16 GB comparison laptop and earlier prototype walkthrough remain deferred by agreement.

See the [cross-phase review and retest](independent-review.md), [31 December shared playback edit tests](edit-latency.md), [playback dropout investigation](../../../desktop/AUDIO.md#shared-playback-investigation-on-the-zbook-31-december-2026) and [0.2.1 review and retest](review.md). The following tables retain the initial preview results.

## Gate results

| Check | Evidence | Decision |
|---|---|---|
| 16-bar beat | No producer sessions recorded. The keyboard and pointer tests exercise parts of this task. | Open. Six of eight first-time producers must finish unassisted within 30 minutes. |
| Live playback | 50 tracks with EQ and compression at 48 kHz. The ZBook's shared WASAPI output supplied 480–1,056 frames. The first 30-minute offscreen scrolling run recorded eight queue underruns across 180,000 callbacks, zero application callback allocations and zero driver errors. Scrolling p99 was 3.817 ms over 108,053 frames. | Failed the zero-dropout criterion. A 128-frame driver run with the full app is still required. |
| Shared editing | 1,000 desktop client edits and 1,000 agent edits through the same engine. Journal replay and the replicas agreed. A separate test forced overlapping edits. | Passed the scripted client test. The desktop side uses the same API as the UI. |
| Accessibility | Across nine views the Windows audit found 975 control instances and zero missing names among the roles it inspects. Keyboard events created a clip and eight notes. | Automated sample passed. The blind participant session is outstanding. |

## What the tests exercised

Local release suites passed 85 root tests and 44 desktop tests, with three root and two GPU cases skipped by the default suites. The two GPU checks ran separately. The audit starts a real engine and feeds events to egui. The packaged Windows app subsequently opened the same fixture in a fresh process with the Inspector still visible at 328 logical points. The audit also checks saving while hidden. Two packaged launches with hidden preferences retained that width. See the [editing guide](../../../desktop/WORKFLOWS.md) and [keyboard controls](../../../desktop/README.md#navigate).

| Task | Implementation and evidence | Remaining checks or limitations |
|---|---|---|
| P2-01 | [Engine process](../../../desktop/IPC.md), validated deltas, drift detection, automatic reconnect and forced-kill recovery. One million serialised batches and 10,000 periodic hashes in memory. | The million-batch test isolates replica logic. The F9 shared-memory ring has independent reader and writer tests. A muted packaged-engine test returned 60 distinct frame sequences in 60 requests, with all 51 meter slots present on the socket fallback. The disconnect grace period is configurable in F10. |
| P2-02 | [Audio output](../../../desktop/AUDIO.md), device picker, queue and callback counters, restart attempts and Windows exclusive option. | Four earlier runs finished with zero measured allocations in the instrumented regions. Three failed continuity. Repeat on the repaired build. Physical unplug, optional backends and driver-specific checks remain open. Direct waits and locks are checked in callback source. Dependencies have no general runtime lock detector. |
| P2-03 | Two non-block-aligned loops join at the expected sample. Tests cover note chasing and count-in. | A large project change or distant seek can interrupt playback while the plan is rebuilt. |
| P2-04 | Browser, Inspector and active editor detach. Named layouts, scale, panel choices and Inspector settings persist. | Test 100% to 200% monitor moves. Exact positions of all detached windows are outside the saved layout. |
| P2-05 | Command palette, keys, remapping and three binding presets. Tests check unique bindings and declared edits. | Presets cover selected keys. Verify all remaps with a keyboard and assistive technology. |
| P2-06 | Named controls, value fields, knobs, faders, menus and curve tools. Native window captures reviewed on Windows. | No complete per-widget screenshot suite or coverage of every transient menu. |
| P2-07 | Instanced timeline drawing, viewport clipping, zoom, waveform levels and scrolling stress draws. | Offscreen timing excludes full window layout and presentation. |
| P2-08 | Pointer and key tests cover selection, transforms, drag cancellation, snap override, zoom, split and undo. One committed edit per completed drag. | More input hardware and track combinations need review. A random-ID test once selected the bottom track. The corrected test targets the first row and separately checks clamping on the last. All 100 local repeats passed. |
| P2-09 | Shared content, editing a copy and making it independent are covered by tests. | Check highlight clarity in first-use sessions. |
| P2-10 | Moving a section splits boundary clips. Reversing the changes restores the original project hash. | Exercise more arrangements with changing tempo and time signatures. |
| P2-11 | [Piano roll](piano.md) with 10,000 notes on Intel UHD Graphics 770. Five-minute offscreen p99 was 6.256 ms after optimisation, down from 19.559 ms. | Passes the 8 ms draw budget for this run. Human 16-bar entry under two minutes remains open. |
| P2-12 | Two injected MIDI channels, per-note editing, live and offline comparison. | Test a physical MPE controller. |
| P2-13 | Seeded timing, groove, quantisation, reversible swing and cursor wrapping. | Manual timing and listening feedback pending. |
| P2-14 | Scale and chord tools, inversions, changing keys and ghost notes. | Test readability on dense songs. |
| P2-15 | Pan modes, law, sends, groups, returns and sidechain routing. Tests cover the solo matrix and detector isolation. | Representative combinations tested. No exhaustive topology claim. |
| P2-16 | Master and selected strip match studio analysis for the same interval. | The live loudness display uses half-second windows. |
| P2-17 | Read, Touch, Latch and Write, curve anchors and replay of thinned automation within 0.1 dB or 0.5% of range. | Check continuous gestures with a person. |
| P2-18 | [Device controls](piano.md#devices), typed entry and reset. Tests cover 40 factory voices and all 128 pads in each kit. | Review more imported instruments interactively. |
| P2-19 | Background index, tags, collections and preview. The worker indexed 100,000 empty WAV files in 87.22 ms during the scrolling run. No new dropouts occurred between the 1,630 and 1,690 second samples. | The timed region covers enumeration. Including file creation, filtering and cleanup the test took 46.26 seconds. No sample decoding. |
| P2-20 | Autosaved journal, author history, version names, restore and reconnect after process termination. | Check the recovery prompts with users. |
| P2-21 | Artificial load identifies the expensive device. The report test checks removal of personal project details. | Attribution is a diagnostic hint. |
| P2-22 | [Unsigned packaging](../../../desktop/PACKAGING.md) for Windows, Linux and macOS, local crash report and packaged engine smoke test. Windows archive extracted and launched on the ZBook. | Fresh-machine installation and launch required on all three targets. |
| P2-23 | [Session brief and recording sheet](sessions.md) prepared. | Recruit eight producers, rank observations, fix or schedule the ten highest-impact findings. |

## Reproduction

Start from the [repository checks](../../../CONTRIBUTING.md#local-checks), then run the [desktop suite](../../../desktop/README.md#development-checks). The UI check requires a new output folder. Its `workspace.json` and `ui-audit.json` are local evidence. The same executable supports [connected agent sessions](../../../desktop/IPC.md#connected-mcp).

See [device constraints and measurements](../../../desktop/AUDIO.md#development-observations-on-30-december-2026) for the first run and the revised feeder's short trial. Keep results from different binaries separate. A preliminary run was stopped after 220 seconds to incorporate the revised reporting rate. The first completed eight-hour muted run started at 19:36 local time on 30 December. It used `./desktop/monitor-audio.ps1 -ScrollFirst30` and recorded ten-second intervals under `desktop/target/soaks`. Count elapsed audio frames and read the final record before reporting an eight-hour result. An interrupted run is incomplete.
