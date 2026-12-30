# Phase 6: Performance and modulation

**Outcome:** Alujo can be played on stage, and anything can modulate anything.
**Features:** TP-9, AR-10, MI-4, MI-5, MI-10, MI-14, SE-1, SE-2, SE-3, SE-4, SE-5, SE-6, SE-8, MX-7, MX-8, MX-9

## Design

### Session model

```rust
struct Scene { order: OrderKey, name: String, tempo: Option<MicroBpm>, meter: Option<Meter> }
struct Slot  { track: TrackId, scene: SceneId, content: ContentId, launch: Launch, follow: Option<Follow> }
struct Launch { mode: Trigger | Gate | Toggle | Repeat, quantise: Option<Tick>, legato: bool, velocity: f64 }
struct Follow { after: Tick, choices: Vec<(FollowAction, f64)> }   // weight per action
// FollowAction: Stop | Again | Previous | Next | First | Last | Any | Other | Jump(SlotId)
```

Slots use the same `Content` as the arrangement, so a clip can be linked between both. Each track plays either session or arrangement; launching a slot takes the track over until "back to arrangement".

### Launch engine

Launches become events with an exact frame, computed from launch quantisation. The next clip is prepared as soon as it is queued, so the switch is gapless. Follow actions use Philox keyed by slot ID and play count. Priority at the same frame: manual launch, scene, follow action.

### Recording a performance (SE-3)

A performance is stored as an event list: launches, stops, knob moves, notes, recorded audio, each with its frame. `session.commit` turns it into arrangement clips and automation. The event list is kept, so the set can also be replayed as performed. That is level D5.

### Looper (SE-4)

Record, overdub, play, undo layer, stop, clear. Each layer is a separate take. The first loop can set the tempo. Audio is aligned by phase 3 calibration. Overdub works on audio and MIDI clips.

### Controllers (SE-5, SE-6)

- **Mapping:** MIDI note, CC, 14-bit CC, pitch bend, OSC address or key to any parameter or command. Range, curve, pickup (jump, catch, scale) and feedback. Learn: touch the parameter, move the control.
- **Scripts:** Lua in a sandbox with no file or network access. Inputs: controller events and project changes. Outputs: commands, operations, controller feedback. Limit: 2 ms per call, on a separate thread.
- **OSC:** documented address space, off by default, local network only after confirmation.

### Sync (TP-9)

| Method | Role | Notes |
|---|---|---|
| Ableton Link | Peer | The Rust binding `rusty_link` and Link itself are GPL-2.0-or-later. Keep it in a separate app-level crate, never in the permissive core |
| MIDI clock | Send, receive | Received clock goes through a tempo filter; jitter shown |
| MTC | Send, receive | 24, 25, 29.97 drop and 30 fps |

With outside sync, the followed tempo is recorded like automation, so the performance can be replayed.

### Modulation (MX-8)

Modulators belong to a track, device or rack: LFO, envelope, step, random, envelope follower, note (velocity, key, pressure, timbre) and macro. `value = clamp(base + automation offset + Σ depth × modulator)`, summed in connection-ID order, in the parameter's own curve. Per-voice modulation is available in native instruments and in CLAP plugins that support it. Knobs show base value and moving range.

### Racks (MX-9)

`Rack { chains: Vec<Chain>, split: Parallel | Bands(freqs) | MidSide | LeftRight, macros: 16 }`. Chains have key, velocity and selector zones with fades. Band splitting uses matched 24 dB/oct crossovers that sum flat in level. Macros can control many parameters with range and curve. Macro variations store all macro values and can be morphed.

### Notes and patterns

- **Step sequencer (MI-4):** lanes with own length, rate, direction, swing and rotation. It is an editor for note content, not a separate clip type. Per-lane settings are stored with the content and expanded when compiled.
- **Per-note behaviour (MI-5):** chance, repeats with ramp, conditions ("every 2 of 4", "first pass only", "if previous played"). "Print" turns the current result into plain notes.
- **MIDI effects (MI-10):** arpeggiator, chord, scale, echo, random, velocity, note length, humanise. They sit before the instrument and use the same `Device` interface with event output.
- **Drum editor and event list (MI-14):** named rows from the drum machine, diamond view, fixed-length entry. The event list shows every event as editable text, and works well with a screen reader.
- **Automation clips (MX-7):** `Content::Automation` placed on automation lanes: loop, link, stretch. Absolute or relative.
- **Clip effects (AR-10):** a small device chain on a clip, rendered inside the clip reader. Its tail can continue past the clip end.
- **Cue and crossfader (SE-8):** cue output to a second pair of channels, pre-listen for browser and slots, crossfader A/B per track with three curves.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P6-01 | Session model and operations | SE-1 | – | 1.4 | Undo, merge and replay tests cover session data |
| P6-02 | Launch engine, launch modes, legato, scenes | SE-1 | P6-01 | 2.0 | 10,000 random launches start on the exact frame without gaps |
| P6-03 | Session view, linked with arrangement | SE-1 | P6-01 | 2.8 | 64 × 32 grid within the frame budget; full keyboard use |
| P6-04 | Follow actions | SE-2 | P6-02 | 0.8 | The same seed gives the same path |
| P6-05 | Performance event recording and commit to arrangement | SE-3 | P6-02 | 1.5 | Committed arrangement of a native set renders the same hash as the event replay |
| P6-06 | Looper and clip overdub | SE-4 | P6-02 | 1.5 | Overdubs align within 1 sample after calibration |
| P6-07 | Mapping with learn, pickup and feedback | SE-5 | – | 1.5 | Every parameter can be mapped from UI, CLI and MCP |
| P6-08 | Lua runtime, OSC, scripts for 5 common controllers | SE-6 | P6-07 | 2.4 | A looping or crashing script never affects audio |
| P6-09 | Cue output, pre-listen, crossfader | SE-8 | – | 0.8 | Cue never leaks to the master in routing tests |
| P6-10 | Link, MIDI clock and MTC | TP-9 | – | 1.8 | Within 2 ms of another Link app for 1 hour; clock jitter below 1 ms |
| P6-11 | Modulators and modulation display | MX-8 | – | 2.8 | 500 connections cost less than 5% of the audio deadline |
| P6-12 | Racks, zones, splits, macros, variations | MX-9 | P6-11 | 2.6 | Band split sums flat within 0.05 dB; nested racks compensate delay |
| P6-13 | Automation clips | MX-7 | – | 1.1 | Links and loops behave like note clips |
| P6-14 | Step sequencer | MI-4 | – | 1.8 | Lanes with different lengths and rates stay in sync for 1,000 bars |
| P6-15 | Per-note chance, repeats, conditions, print | MI-5 | – | 0.9 | Printed notes equal what was heard |
| P6-16 | MIDI effects | MI-10 | – | 1.5 | No stuck notes in random start, stop and bypass tests |
| P6-17 | Drum editor and event list | MI-14 | – | 1.5 | Edits match the piano roll exactly |
| P6-18 | Clip effects | AR-10 | – | 0.7 | Linked clips can share or separate effects |
| P6-19 | Long-run live test with simulated controller | – | P6-05, P6-08, P6-12 | 0.6 | 8 hours, zero dropouts, stable memory |
| P6-20 | Rehearsals and one public performance with at least 3 artists (person) | – | P6-19 | 0 | Problems fixed before the gate |

The parts are mostly independent: session (01–06, 09), control (07, 08, 10), modulation (11–13), notes (14–18).

## Gate procedure

1. An artist plays a 30-minute set with clip launching, a hardware controller and a live input at 128 frames (person). Zero dropouts, no stuck notes.
2. Save it, replay the events offline, and commit to the arrangement. For native devices plus recorded input, both renders give the same hash.
3. Unplug and reconnect the controller and the audio interface during a second set. Recovery takes less than 5 seconds.

## Risks

- **Two playback sources per track confuse users.** Make the takeover state visible on each track and test it with people new to Live.
- **Modulation makes parameters hard for agents to read.** `query` returns base value, modulation range and sources as separate fields.
