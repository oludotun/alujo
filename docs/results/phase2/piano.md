# Piano roll and devices

30 December 2026 · [Phase 2 tasks](../../spec/phase-02.md) · [Native controls](../../spec/phase-01-engine.md)

## Enter and edit notes

1. Select a MIDI or instrument clip and press **F7**. The editor shows one pass through the pattern of a looped clip. Edits also affect its linked copies.
2. Choose the grid, then click to draw. Drag a note to move it or its right edge to resize it. Hold Alt during a drag for unsnapped timing. Right-click to delete. Press Escape to discard a drag.
3. Open **Draw** to switch tools. Paint fills crossed steps. Slice splits at the cursor. Glue joins to the next note at the same pitch. Mute toggles a note individually.
4. Use **Step** for typed pitch, velocity, duration and position. **Previous note** and **Next note** step through the pattern in chronological order and audition the selected pitch. Apply changes to that note or enter a new one. With the grid focused, use arrows to move the cursor and Enter to add a note and advance.
5. Open **Lanes** to show multiple rows. Drag at a note onset to set its attack velocity, release velocity or chance. Select a note first to distinguish voices in a chord. Add a MIDI CC lane by controller number. The editor saves any CC. Native sampler velocity and CC1 have the [Phase 1 mappings](../../spec/phase-01-engine.md#drums-and-sampler).
6. Open **Scale** to highlight or snap pitches. Scale changes follow the key at the note onset. **Follow chord track** limits choices to the current chord when present. Choose a stamp and its inversion to insert several notes in one edit. **Draw → Ghost notes** toggles an overlay of other clips playing at this position.

### Timing

**Quantise** moves note starts toward the selected grid. Strength controls how far they move. Range limits the original distance from the nearest grid point, as a percentage of half a grid step. Note ends are optional. Set strength to zero to preserve the original positions.

Swing, groove templates and seeded humanise add playback offsets. The stored starts remain at the quantised positions. **Reroll** changes the humanise seed. Apply the result to hear it. **Clear swing, groove and humanise** removes the offsets while keeping the written notes. To reverse quantisation itself use Undo.

The engine compiles the first values of the `timing` and `humanise` note expression lanes as signed tick offsets. The editor also stores `humanise_seed` when humanise is enabled. Philox uses the project seed, the secondary seed and the stable note ID. Inserting another note does not reroll existing notes.

### MPE

Connect an MPE controller. Open **MPE → Scan MIDI inputs** and choose the port. Use one member channel per note. Match the bend range to the controller, either ±48 or ±2 semitones. The first key press starts the take at the beginning of this pattern. The tempo map converts MIDI timestamps to ticks. Release keys and choose **Finish** to add the take as one batch. **Discard** and Escape discard it. Finish before selecting another clip or closing the app.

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
cargo test --release -p alujo-studio --lib expression_tests
cargo test --release --manifest-path desktop/Cargo.toml --lib gpu::unchanged_geometry -- --ignored --nocapture
cargo test --release --manifest-path desktop/Cargo.toml --test piano_gpu -- --ignored --nocapture
```

The Windows release run passed 10 piano tests, 3 device tests and 2 synth expression tests. The checks cover all 40 factory synth presets, 128 pads in each kit, parameter operations and reset, named controls on the initial piano and parameter surfaces, pointer and keyboard entry of eight distinct notes, seeded timing, sliced expression and key changes within a clip.

The MIDI test injects synthetic events from two member channels into the parser, writes them through the studio operations, edits a pitch curve and checks the 128-frame live output against the offline render. Separate tests exercise individual synth voices, offset attacks and changing expression. These checks leave physical MIDI timing, controller compatibility, sustained use of assistive technology and the two-minute human entry task open.

### 10,000 notes on the ZBook

The [GPU test](../../../desktop/tests/piano_gpu.rs) requires integrated graphics. It verifies the rendered note pixels, warms up for 12 frames and times five minutes at a target cadence of 60 Hz. It draws the actual piano roll, 10,000 notes, velocity lane and moving playhead at 1280 × 800. Timing starts before UI preparation and ends after GPU completion. It excludes pacing sleep, window presentation, the surrounding desktop panels and physical input. Set `ALUJO_PIANO_PNG` to a new filename to save the initial frame. Set `ALUJO_PIANO_SECONDS` for shorter diagnostic runs.

| Windows release, Intel UHD Graphics 770, Vulkan | Frames | Median | p99 | Maximum |
| --- | ---: | ---: | ---: | ---: |
| Initial implementation, 300 s | 17,816 | 5.877 ms | 19.559 ms | 53.998 ms |
| Revised renderer, 15 s diagnostic | 896 | 3.764 ms | 16.273 ms | 19.778 ms |
| Revised renderer, 300 s | 18,000 | 3.415 ms | 6.256 ms | 14.687 ms |

The revised five-minute run met the 8 ms p99 budget on this laptop. Another audio and scrolling graphics test was running concurrently. Builds and other activity varied between runs, so these measurements cannot isolate the improvement from the renderer changes. The 8-core, 16 GB reference laptop check is deferred.

The renderer reuses GPU buffers when the instance bytes match and combines overlapping bars in dense expression lanes. The initial frames before and after these changes produced byte-identical PNGs. The GPU cache test checked reuse, changed geometry and eviction while retaining a reference to an earlier buffer. Moving the playhead leaves most notes unchanged in this benchmark. Zooming, panning and large simultaneous edits can require fresh geometry.
