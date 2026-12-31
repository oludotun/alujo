# Phase 4 · Windows offline checks

31 December 2026 · Windows x64 release builds. This preview adds instrument playback, routing, printing and portability to the [initial desktop implementation](desktop.md). The phase acceptance gate remains open.

## Results

| Check | Observation |
|---|---|
| Helper isolation | The bridge rejected malformed headers, events and nonfinite samples. Its process tests exercised startup timeout, late results, eight misses, fade, suspension, restart limit, orphan cleanup and the maximum audio layout. |
| Pinned CLAP and VST3 examples | Eight opt-in tests passed. The CLAP synth was silent up to note offset 29 and returned to silence after release. The gain chain included a 100-instance test with 16 sample-exact blocks. No long-duration leak claim is made. |
| Background scan | 500 distinct file paths backed by two test binaries. The scanner retained 475 good entries and blocked the 25 deliberately exiting children. Reading the saved cache gave the same counts. The paced run took 30.68 seconds. |
| Repeatability | The CLAP gain and polysynth, VST3 gain and stateful VST3 gain were stable. A process-dependent gain varied. A component that refused to restore failed. A factory that exited was blocked. Results concern these fixtures only. |
| Project state | The two gain formats applied 0.25 gain exactly on reopen. Undo, redo, stacking, corrupt state, changed binaries, relocation, stale freeze keys and truncated audio were exercised. |
| Verified transfer | A CLAP instrument fed an automated VST3 effect whose gain varies by process. After printing and exporting, both local fixture copies were taken offline and the project directory moved. Verification and a fresh render matched the frozen output. A separate native project was copied into a verified bundle and checked again after the move. These checks used the same computer. |
| Editing | A short native instrument project kept the same master samples through freeze, consolidation, bounce, resample and undo. An impulse on the second and thirty-second stereo pairs arrived at frame 70 on paths with lookahead, mid/side processing and sends before or after effects. |

## Operating limits

- Run only trusted plugins. A helper runs with your account's permissions. Projects identify plugins by format, ID and digest. The local catalog supplies the executable path.
- Windows supports CLAP and VST3 in this build. The host accepts compatible effects and instruments with up to 32 stereo output buses. The selected bus is returned as stereo. A mono CLAP synth can feed both channels. Additional bus tracks run separate instances fed by the same note clips. Routing uses stereo pairs, including a mid/side option. It does not mix arbitrary single-channel coefficients or share one synth's internal voices across outputs.
- Host sharing groups adjacent direct, unautomated, zero-latency effects without pin overrides or freezes. The default groups by plugin type. Overrides live in local settings. Timed, buffered or routed effects and inserts on different tracks stay separate. The graph preserves each period of compensation when calls are combined. Offline printing uses independent helpers.
- Stable parameter IDs drive at most 16 automated controls per device. Exact anchors are sent at their sample offsets and ramps are sampled every 64 frames. A block carries at most 256 events including notes and initial values. Opaque states are limited to 1 MiB. Dynamic bus or latency changes require a rescan and reconfiguration.
- Generic controls persist a settled edit as an undoable device operation. The Windows editor opens in a separate process and applies changes on close. There is no live editor monitoring or periodic checkpoint of an open window. The previous committed state remains available if the editor fails. Commercial editor resize, scaling, licensing and protection require manual checks.
- Search includes project tags, native sound lists, scanned defaults, VST3 program-change parameters and CLAP stepped parameters named preset, program or program change. Alujo preset files include available plugin state. Vendor file formats and CLAP discovery providers are outside this preview.
- Freeze records the device's content key and a BLAKE3 digest of stereo float32 audio. Keys conservatively include the project signal graph, so an unrelated track edit can require a fresh freeze. The engine checks size, digest and samples on read. Verified bundles include the project, media, states, prints and receipt. They exclude executable libraries. A stable report never exempts a plugin from printing.
- Remaining gates include Audio Units on macOS, full note-expression and modulation support, the preselected commercial plugin matrix, independent cross-machine verification and a one-hour crash exercise during playback. No physical I/O or long-running job is started by the checks here.

## Reproduce

Use the [host checks](../../../plugins/README.md) to build the pinned examples. The [Windows workflow](../../../.github/workflows/plugins.yml) builds the negative controls from disposable source copies and checks the HTML and JSON artifact on scheduled or manual runs. The workflow does not publish a public site. The scanner stress test requires a fresh settings directory on the same volume as the trusted fixtures.

For a separate report, point the packaged executable at a dedicated directory containing only trusted libraries. Use a private settings folder to avoid changing the normal catalog.

```powershell
$env:ALUJO_HOME = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
& ./Alujo.exe --plugin-report ./trusted ./compatibility
```

Each plugin runs in fresh processes against ten seconds of synthetic notes or stereo test signals at 48 kHz. The report compares baseline and parameter-change hashes, repeats state recall where supported, and measures the aligned difference for unequal outputs. Open `compatibility/index.html` for the summary or `compatibility/results.json` for the measurements.
