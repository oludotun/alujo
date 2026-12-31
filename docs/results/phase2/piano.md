# Piano roll and devices

30 December 2026 · [Phase 2 tasks](../../spec/phase-02.md) · [Native controls](../../spec/phase-01-engine.md)

## Enter and edit notes

1. Select a MIDI or instrument clip and press **F7**. The editor shows one pass through the pattern of a looped clip. Edits also affect its linked copies.
2. Choose the grid, then click to draw. Drag a note to move it or its right edge to resize it. Hold Alt during a drag for unsnapped timing. Right-click to delete. Press Escape to discard a drag.
3. Open **Draw** to switch tools. Paint fills crossed steps. Slice splits at the cursor. Glue joins to the next note at the same pitch. Mute toggles a note individually.
4. Use **Step** for typed pitch, velocity, duration and position. **Previous note** and **Next note** step through the pattern in chronological order and audition the selected pitch. Apply changes to that note or enter a new one. With the grid focused, use arrows to move the cursor and Enter to add a note and advance.
5. Open **Lanes** to show multiple rows. Drag at a note onset to set its attack velocity, release velocity or chance. Select a note first to distinguish voices in a chord. Add a MIDI CC lane by controller number. The editor saves any CC. Native sampler velocity and CC1 have the [Phase 1 mappings](../../spec/phase-01-engine.md#drums-and-sampler).
6. Open **Scale** to highlight or snap pitches. Scale changes follow the key at the note onset. **Follow chord track** limits choices to the current chord when present. Choose a stamp and its inversion to insert several notes in one edit. **Draw → Ghost notes** toggles an overlay of other clips playing at this position.

### Edit several notes

Choose **Draw → Select**, then drag a box from empty space. Shift-click toggles individual notes. Shift-drag from empty space adds another box. The **Edit** menu shows the selection count. Click an empty step with **Select** to clear the selection and move the cursor without inserting a note.

Drag any selected note to move the group. Drag its right edge to change all selected durations together. The group stops at the pitch and pattern limits. **Edit** includes transpose, move, mute, delete, cut, copy, paste and duplicate. Quantise applies to the selection when one exists and otherwise to the pattern.

Use **Ctrl+C**, **Ctrl+X** and **Ctrl+V** on Windows and Linux, or **Cmd** on macOS. Alujo keeps the notes locally across clips in this project. The system clipboard carries only the note count. Choose a destination step in **Select** mode, then paste. The new notes retain their relative timing, velocity and expression and receive new IDs. If the selection will not fit, move the cursor earlier or choose a longer pattern.

### Timing

**Quantise** moves note starts toward the selected grid. Strength controls how far they move. Range limits the original distance from the nearest grid point, as a percentage of half a grid step. Note ends are optional. Set strength to zero to preserve the original positions.

Swing, groove templates and seeded humanise add playback offsets. The stored starts remain at the quantised positions. **Reroll** changes the humanise seed. Apply the result to hear it. **Clear swing, groove and humanise** removes the offsets while keeping the written notes. To reverse quantisation itself use Undo.

The engine compiles the first values of the `timing` and `humanise` note expression lanes as signed tick offsets. The editor also stores `humanise_seed` when humanise is enabled. Philox uses the project seed, the secondary seed and the stable note ID. Inserting another note does not reroll existing notes.

### MPE

Connect an MPE controller. Use one member channel per note. Open **MPE**, match the bend range to the controller (±48 or ±2 semitones), then **Scan MIDI inputs** and choose the port. Start playback or arm during playback. Only notes played inside the selected clip enter the take. The playhead position, clip offset, pattern loop and tempo map determine where the notes land. Held notes close at a pattern wrap. For an independent take starting at the first key press, enable **Free take** before choosing the input.

Choose **Finish** to add the take as one batch. If the input queue overflowed in Replace mode, Finish preserves the existing notes. Choose **Overdub partial take** to add the recovered notes or **Discard** to abandon them. **Discard** and Escape discard it. Finish before selecting another clip or closing the app. The recorder uses the same monotonic clock for MIDI callback arrival, transport observations and Finish. The observed playhead can lag the engine by a status update and device latency is uncalibrated.

The native synth reads per-note `pitch` in semitones, `pressure` from 0 to 1 and `timbre` from 0 to 1. Channel bend controls pitch, pressure raises amplitude up to 50%, and CC74 moves cutoff up or down by up to two octaves. Polyphonic key pressure also maps to the corresponding note. The curve points are relative to note onset and interpolate in sample time. The synth updates modulation every 16 frames in both live playback and export. The drum generator and sampler do not interpret these three synth modulations.

Select the note and enable the corresponding expression lane. Drag across the selected duration to shape the curve, or choose **Lanes → Draw on the selected note** and draw directly over it. Choose **Off** to return to dragging notes.

## Devices

Select an instrument, audio track, bus or master and open **Devices**. The first row shows the chain. Choose a device to edit or **+ Device** to add a source or effect. Tracks accept one native instrument before the effects. **Earlier** and **Later** change the insert order. **Remove** also removes automation targeting that device.

Click a value to type or drag it to adjust. For a discrete control, click its name to choose an option such as **Mode · Low-pass**, or enter its number. The synth groups controls under **Voice and filter**, **Envelopes**, **Oscillators** and **Modulation**. Hover over a parameter name for the project parameter ID and help.

Use the reset arrow beside a modified value to remove that override or **Reset all** to restore factory values. The drum cutoff shown at reset is the full-velocity value. Changing the preset clears parameter overrides. Existing automation retains priority. Compressor, gate and envelope-following filter can select a sidechain source.

Select a drum pad by MIDI key to adjust its parameters. Add an imported asset as a region on a sampler or drum kit. Regions can set key and velocity limits, routing, gain, pitch, modulation, envelopes, sample bounds and sustain loop points.

## Checks

Run from the repository root with the desktop toolchain and native audio dependencies installed.

```sh
cargo test --release --manifest-path desktop/Cargo.toml --lib piano -- --nocapture
cargo test --release --manifest-path desktop/Cargo.toml --bin alujo-desktop devices
cargo test --release --manifest-path desktop/Cargo.toml --bin alujo-desktop timeline
cargo test --release -p alujo-kernel --features project --lib expression_tests
cargo test --release --manifest-path desktop/Cargo.toml --lib gpu::unchanged_geometry -- --ignored --nocapture
cargo test --release --manifest-path desktop/Cargo.toml --test piano_gpu -- --ignored --nocapture
```

The Windows release runs passed 15 piano tests, 3 device tests and 2 synth expression tests. The checks cover selection and group commands, native clipboard events, atomic edits to 100 notes, transport offsets and pattern wrap, all 40 factory synth presets, 128 pads in each kit, parameter operations and reset, named controls on the initial piano and parameter surfaces, pointer and keyboard entry of eight distinct notes, seeded timing, sliced expression and key changes within a clip.

The MIDI test injects synthetic events from two member channels into the parser, writes them through the studio operations, edits a pitch curve and checks the 128-frame live output against the offline render. Separate tests exercise individual synth voices, offset attacks and changing expression. These checks leave physical MIDI timing, controller compatibility, sustained use of assistive technology and the two-minute human entry task open.

### 10,000 notes on the ZBook

The [GPU test](../../../desktop/tests/piano_gpu.rs) requires integrated graphics. It verifies the rendered note pixels, warms up for 12 frames and times five minutes at a target cadence of 60 Hz. It draws the actual piano roll, 10,000 notes, velocity lane and moving playhead at 1280 × 800. Timing starts before UI preparation and ends after GPU completion. It excludes pacing sleep, window presentation, the surrounding desktop panels and physical input. Set `ALUJO_PIANO_PNG` to a new filename to save the initial frame. Set `ALUJO_PIANO_SECONDS` for shorter diagnostic runs.

| Windows release, Intel UHD Graphics 770, Vulkan | Frames | Median | p99 | Maximum |
| --- | ---: | ---: | ---: | ---: |
| Initial implementation, 300 s | 17,816 | 5.877 ms | 19.559 ms | 53.998 ms |
| Revised renderer, 15 s diagnostic | 896 | 3.764 ms | 16.273 ms | 19.778 ms |
| Revised renderer, 300 s | 18,000 | 3.415 ms | 6.256 ms | 14.687 ms |

The revised five-minute run met the 8 ms p99 budget on this laptop. Another audio and scrolling graphics test was running concurrently. Builds and other activity varied between runs, so these measurements cannot isolate the improvement from the renderer changes. The 8-core, 16 GB reference laptop check is deferred.

The table predates the change to persistent world coordinates. The original comparison held the viewport still and moved only the playhead. For the current renderer set `ALUJO_PIANO_SCROLL=1` to exercise zoom and horizontal scrolling too. A 15-second diagnostic with both enabled during concurrent builds on the same Intel adapter measured 900 frames, 2.984 ms median, 5.459 ms p99 and 6.521 ms maximum. The five-minute moving viewport run completed all 18,000 frames with 2.867 ms median, 5.254 ms p99 and 14.211 ms maximum on the same adapter during concurrent development work.

In that version, piano notes, dense velocity columns, Playlist note previews and waveforms retained GPU buffers across viewport changes. A small transform uniform positions each layer. The GPU test checked that 119 different transforms reused the original 10,000-note buffer and that new geometry received a new buffer. CPU preparation alone measured 0.124 ms p99 over 307 frames with the stationary viewport. The Playlist waveform preview uses clip offsets, content start and end frames, reverse, transposition, loop boundaries and the tempo map. Its finest peak buckets span 64 audio frames.

### Dense piano roll on the ZBook, 30 December 2026

Two subsequent five-minute runs of the 0.2.2 release with a moving playhead missed the target at 8.383 and 8.496 ms p99. The slowest part of the instrumented frames was the wait for GPU completion.

The [updated renderer](https://github.com/oludotun/alujo/commit/a802cb9e570bf7e24cb8f31a2684cd75276bde31) groups identical horizontal scanlines between rectangle edges. It draws one texture row per band, at the original physical height. The texture remains in use while the playhead moves. Selection, drag previews, text and expression curves stay live. A changed view, clip or project revision refreshes the grid and notes. Small patterns, projects with over 65,536 notes in the edited pattern, oversized views and excessive overdraw use the existing instance renderer. The compressed path limits the source area to 8,388,608 pixels.

| Updated renderer on Intel UHD Graphics 770, Vulkan | Frames | Median | p99 | Maximum |
| --- | ---: | ---: | ---: | ---: |
| Moving playhead, fixed view, 300 s | 18,000 | 2.185 ms | 5.736 ms | 16.292 ms |
| Moving playhead with continuous scroll and zoom, 300 s | 18,000 | 2.976 ms | 7.164 ms | 14.144 ms |

Both runs used the unchanged 10,000-note GPU test at 1280 × 800 and 60 Hz with Windows ASIO release features. The fixed-view readback matched the previous renderer pixel for pixel. The 8 ms target applies to p99. Individual frames exceeded it in both runs. The original muted audio endurance test continued throughout and still showed zero dropouts and missed callbacks at 9,510 seconds. Render overruns remained visible on that separate engine. This is concurrent testing on the development ZBook. The reference laptop and interactive producer trials remain open.

### Independent review on the ZBook, 31 December 2026

The scrolling test missed the p99 target in a short, lower-priority run during compilation (8.136 ms) and then in a five-minute run at normal priority. The [renderer](../../../desktop/src/gpu/scene.rs) now checks the previous six band references for identical pixel rows. It stores only one copy of a matching row, compares every pixel before sharing, and can update part of a taller existing texture. Overlay drawing and the benchmark are unchanged.

The compression regression reconstructs all 128 source rows from four stored rows, including an outlier that differs by one pixel. The GPU readback from the moving viewport after 12 warm-up frames gave identical PNGs before and after the change (SHA-256 `e5fb709adb24652dd6ededed5b975bdc90d692af6bc70e39c52514c01205e3d2`). This checks one frame. The five-minute timing results are reported separately.

| Scrolling and zooming at 60 Hz, Intel UHD 770, Vulkan | Frames | Median | p99 | Maximum |
| --- | ---: | ---: | ---: | ---: |
| Before, 300 s | 17,999 | 3.010 ms | 10.061 ms | 28.154 ms |
| After, 25 s during compilation and recovery tests | 1,499 | 3.099 ms | 9.791 ms | 32.404 ms |
| After, 300 s | 18,000 | 2.955 ms | 7.459 ms | 16.700 ms |

The final run passed the 8 ms p99 target at the original 1280 × 800 resolution with 10,000 notes. The long recording and playback jobs continued during both five-minute runs. Background load was not controlled. The measurements do not isolate the effect of row sharing or establish that every run under load will pass.
