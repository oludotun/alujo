# Phase 2: First usable desktop app

**Outcome:** a producer can make a beat by hand, and see an agent's edits arrive in the same project.
**Features:** TP-1, TP-3, TP-5, AR-1, AR-7, MI-1, MI-2, MI-3, MI-9, MX-1, MX-2, MX-5, MX-6, BR-1, UX-1, UX-2, UX-4, UX-12

**[Entry checks](phase-00.md#before-phase-2)** — Development can start on the [HP ZBook Fury 16 G9](../results/phase0/zbook.md). The second-laptop comparison and outstanding [hands-on prototype checks](../../lab/ui-checks.md) can follow when equipment and time permit. Keep the Phase 2 product tests below separate.

## Design

### Screen layout

The [approved design](../decisions/0006-graphite.md) uses Option A's Playlist and floating Channel rack in Option B's Graphite colours. The right Inspector follows the selection. Remember its last visibility and preferred width between sessions, including when it was hidden before quitting. The editor can also dock below the Playlist as shown here. See [implementation and test results](../results/phase2/README.md).

```text
┌ Transport: play stop record loop | 1.1.0 | 120.00 | 4/4 | C minor | metronome | CPU | latency ┐
├──────────┬───────────────────────────────────────────────────────────┬──────────┤
│ Browser  │ Sections · chords · tempo · markers                       │ Inspector│
│ search   │ Track headers │ Arrangement                               │ of the   │
│ tags     │               │                                           │ selection│
│ files    ├───────────────────────────────────────────────────────────┤          │
│ preview  │ Lower panel: piano roll | devices | mixer | history       │          │
├──────────┴───────────────────────────────────────────────────────────┴──────────┤
│ Status: hint for the item under the pointer | background jobs | messages         │
└──────────────────────────────────────────────────────────────────────────────────┘
```

Every panel can be detached to its own window, and layouts can be saved. The window arrangement is a user setting, not part of the song.

### UI structure

- The UI holds a read-only copy of the project and updates it from committed batches (F9).
- User actions become commands. A command has an ID, a title, an enabled rule, a shortcut, and either an operation or a view change. Menus, shortcuts, the palette and the accessibility tree all come from the command list.
- **CI check:** any command that changes the song without an operation fails the build.
- Timeline, piano roll and meters are drawn with instanced wgpu shapes. Waveforms use stored minimum/maximum levels at 1:64, 1:512 and 1:4096.
- While dragging, the UI shows a local preview. Release commits one batch. Escape cancels.
- If an agent changes something the user is dragging, the drag continues, and the commit follows the normal rebase rules. Conflicts show who changed what, with "keep mine" and "keep theirs".

### Arrangement interactions

| Action | Mouse | Keys |
|---|---|---|
| Select, add to selection | Click, Shift-click, box | Arrows, Shift-arrows |
| Move, copy | Drag, Ctrl-drag | Alt-arrows, Ctrl-D |
| Linked copy | Ctrl-Alt-drag | Ctrl-Shift-D |
| Resize, loop out | Drag edge, drag upper edge | Shift-Alt-arrows |
| Split | Double-click with the split tool | S |
| Zoom | Ctrl-wheel, pinch | + and −, Z to fit the selection |
| Ignore the grid | Hold Alt | – |

macOS uses Cmd for Ctrl. Presets imitating Live, FL Studio and Logic shortcuts are included.

**Linked clips (AR-7)** share one `Content`. They show a link mark, and editing one highlights the others. "Make unique" copies the content.

**Sections (TP-3)** sit above the timeline. Moving one moves clips, automation, chords and markers in its range on all tracks. Clips crossing its edges are split first. Tempo and time-signature changes move too, unless the user turns that off.

### Piano roll

- Draw, paint, slice, mute and glue tools. The right mouse button deletes, as in FL Studio.
- Last-used length and velocity are remembered. Notes are heard on click.
- Lanes below: velocity, release velocity, chance, any CC, pitch bend, pressure, timbre. Several can be open.
- **MPE (MI-2):** select a note and edit its pitch, pressure and timbre curves on top of the note.
- **Scale lock (MI-9):** off, highlight, or snap; follows the key and optionally the chord track. Chord stamps come from a list with inversions. Ghost notes show other clips at the same position.
- **Quantise (MI-3):** grid, strength, range, note ends, swing, groove template. Humanise uses a stored seed, so running it again gives the same result; "reroll" changes the seed.

### Mixer and automation

- **Strip:** input, inserts, sends, pan (balance, stereo pan, dual), fader, meter, mute, solo, solo-safe, arm, output.
- **Pan law:** constant power, −3 dB in the centre by default, stored in the project.
- **Solo** also keeps the returns and groups that the track feeds, plus sidechain sources (silently).
- **Meters (MX-5):** peak and RMS on every strip. LUFS, true peak, correlation and spectrum on the master and any selected track.
- **Automation (MX-6):** curves with step, linear, exponential and S-shape. Read, touch, latch and write modes. Recorded points are thinned to within 0.1 dB or 0.5% of the range.

### Diagnostics (UX-12)

A panel with audio load per track and device, worst block in the last minute, dropouts with time and suspected cause, latency per part of the path, and driver details. "Copy report" creates text without personal file paths.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P2-01 | Engine process, socket protocol, project copy, drift check | – | – | 2.4 | 1 million batches keep two copies identical; the UI reconnects after an engine kill |
| P2-02 | Real-time engine: device selection, WASAPI, CoreAudio, ALSA, PipeWire and JACK through `cpal`; allocation and lock detector | TP-1 | P2-01 | 2.6 | 8 hours with no allocation on the audio thread; unplugging the device recovers |
| P2-03 | Transport: play, stop, loop, locate, metronome, count-in, note chasing | TP-1 | P2-02 | 1.2 | Loop seams are sample-accurate |
| P2-04 | App shell: windows, docking, scaling, multi-monitor, settings | UX-2 | P2-01 | 3.0 | Correct when moved between 100% and 200% displays |
| P2-05 | Command system, shortcuts, palette, accessibility tree | UX-4 | P2-04 | 1.6 | Every command can be found, run and remapped by keyboard |
| P2-06 | Widget set: knob, fader, list, menu, curve editor, text and number entry with units | – | P2-04 | 2.6 | Accessibility-tree and screenshot tests for each widget |
| P2-07 | Timeline renderer: grid, waveforms, clips, culling, zoom | AR-1 | P2-04 | 3.2 | F10 frame budget with the phase 0 stress project |
| P2-08 | Arrangement editing for all track kinds | AR-1 | P2-05, P2-07 | 3.4 | Every row of the interaction table has an automated test |
| P2-09 | Linked clips | AR-7 | P2-08 | 0.6 | Editing one updates all; unlink is independent |
| P2-10 | Sections, chord, tempo and marker lanes | TP-3 | P2-08 | 1.8 | Moving a section and undoing it restores the hash |
| P2-11 | Piano roll core | MI-1 | P2-05, P2-07 | 3.6 | 10,000 notes within the frame budget; 16-bar pattern entered in under 2 minutes by a tester |
| P2-12 | Expression lanes and MPE | MI-2 | P2-11 | 1.7 | An MPE controller recording edits and plays back correctly per note |
| P2-13 | Quantise, swing, groove, humanise | MI-3 | P2-11 | 0.9 | Same seed gives the same result; grid notes stay unchanged when swing is removed |
| P2-14 | Scale lock, chord stamps, ghost notes | MI-9 | P2-11 | 0.9 | Works with key changes inside a clip |
| P2-15 | Mixer view, sends, returns, groups, sidechain routing | MX-1, MX-2 | P2-06 | 2.7 | Solo and routing table tested in all combinations; cycles rejected with an explanation |
| P2-16 | Metering | MX-5 | P2-15 | 1.1 | Matches phase 1 analysis on the same audio |
| P2-17 | Automation lanes and write modes | MX-6 | P2-08, P2-15 | 1.7 | Replaying a recorded fader move stays within the thinning limit |
| P2-18 | Device panel for the native devices | – | P2-06 | 1.5 | All parameters reachable, with typed entry and default reset |
| P2-19 | Browser: index, tags, collections, preview in tempo and key | BR-1 | P2-04 | 1.6 | 100,000 files indexed in the background without dropouts |
| P2-20 | Autosave, recovery screen, named versions, history panel with author filter | TP-5 | P2-01 | 0.9 | After a forced kill, at most the current gesture is lost |
| P2-21 | Diagnostics panel | UX-12 | P2-02 | 0.5 | Names the device in an artificial overload |
| P2-22 | Packages for three platforms, unsigned, with crash reports the user chooses to send | UX-1 | P2-04 | 0.5 | Installs and runs on clean machines |
| P2-23 | Usability sessions with 8 producers (person) | – | P2-11, P2-15, P2-19 | 0 | Findings ranked; the worst ten fixed or scheduled |

Build order: shell and widgets first, then timeline, then piano roll and mixer in parallel.

**Tempo-matched preview.** Phase 2 changes tempo with simple resampling, so pitch moves too. The proper version replaces it when time-stretch arrives in P3-06.

## Gate procedure

1. **Beat test (person):** 8 producers who have not seen Alujo build a 16-bar beat with drums, bass and chords. At least 6 succeed within 30 minutes without documentation.
2. **Playback test:** 50 tracks, 128 frames, 48 kHz, 30 minutes on the ZBook while the UI scrolls. Zero dropouts. Repeat on the reference laptop when available and record that result separately.
3. **Shared editing test:** a script makes 1,000 UI edits while an agent client makes 1,000 more. Every edit is either in the log or was visibly rejected. Both project copies have the same hash.
4. **Accessibility check:** the tree has no unnamed controls. One blind tester creates a clip and enters 8 notes (person).

## Risks

- **egui layout limits in dense panels.** Large panels are custom-drawn anyway; keep layout code separate from drawing.
- **WASAPI latency.** Offer exclusive mode. The ASIO build option is prepared here and tested with recording in phase 3.
