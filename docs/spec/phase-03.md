# Phase 3: Recording and audio editing

**Outcome:** a band or singer can record, comp, edit and time-correct audio without fear of losing a take.
**Features:** TP-6, AR-2, AR-3, AR-4, AR-5, AR-6, AR-11, AR-13, MI-7, MI-8, RE-1, RE-2, RE-3, RE-4, RE-5

## Design

### Recording path

```text
device callback → lock-free ring per input → disk writer thread → RF64 file in recording/
                └→ monitor path → output
```

- The ring holds 10 seconds per input. The writer flushes every 250 ms.
- Files grow in `recording/<session>/` and have a small side file with start frame, rate, input name and latency. The header is valid from the first write, so a crashed file opens in any editor.
- On stop, the file is hashed, moved to the store, and `record.commit` adds clips and takes as one batch.
- On start-up, leftover sessions appear in a recovery screen with waveform and "restore" or "delete".
- Free disk space is checked before recording and shown as remaining time. Below 2 minutes, recording stops cleanly.
- If the disk cannot keep up, the exact gap is marked in the clip. It is never hidden.

### Placement and latency (RE-4)

`clip start = callback position − input latency − output latency + user offset`

Calibration plays a sweep through a cable from output to input, finds the peak of the cross-correlation, and stores round-trip latency per device, rate and buffer size. Without calibration, driver-reported values are used and marked "estimated".

### Monitoring (RE-2)

Modes: off, auto (heard when stopped or recording), always. For an armed track the engine builds a **low-latency path**: devices above a set latency limit (default 3 ms) are bypassed on that path, and delay compensation is not applied to it. Bypassed devices are marked. Input is recorded dry by default.

### Punch, loops, takes and comping

- **Punch (RE-3):** range or by foot switch. Recording actually starts at pre-roll, so clip edges can be extended later.
- **Loop recording:** one file, cut into takes at each pass.
- **Takes (AR-4):** a `TakeLane` belongs to a track and holds clips. A comp is a list of `{ range, take, crossfade }`. Dragging over a take selects that range. Default crossfade is 10 ms equal power.
- Takes can be grouped across tracks, so a drum kit is comped as one.

### Time-stretch and warping (AR-5)

`Warp { mode, markers: [{ source: Frame, at: Tick }], formants, transients }`. Between markers, timing is linear.

| Mode | For | Method |
|---|---|---|
| Beats | Drums, loops | Slices at transients, crossfades, optional short loops |
| Tones | Vocals, bass | Pitch-synchronous overlap-add |
| Full | Mixes, pads | Spectral stretch |
| Resample | Tape effect | Changes speed and pitch together |

"Full" is a Rust port of signalsmith-stretch (MIT) on our own FFT and maths, because the C++ version cannot keep level D2 (see F2). Keep its notice and compare against the original by listening and by spectral distance. Live playback and export use the same code and settings.

### Random-access reader

`ClipReader::read(start_frame, out)` returns any range of processed clip audio, not only the next block. Streaming, waveforms, analysis, freeze and later ARA use it. Streaming keeps 500 ms ahead per clip plus the first 200 ms of every clip near the playhead. A late read outputs silence with a fade and counts as a disk dropout. Offline render waits instead.

### Editing

- **Non-destructive (AR-2):** trim, split, fades with 4 shapes, crossfades, gain, reverse, polarity. Gain can be drawn as a line on the clip.
- **Time selection (AR-3):** delete, cut, insert, duplicate, with ripple off, per track, or all tracks. Razor areas can cover several tracks and lanes. Linked track groups edit together.
- **Transients (AR-6):** spectral-flux onset detection with adaptive threshold and backtracking to the start of the attack. Results are stored per asset and version. Actions: slice to clips, slice to drum machine, quantise audio by moving warp markers, extract groove.
- **Clean-up (AR-13):** strip silence with threshold, minimum length and padding; normalise to peak or LUFS; batch rename, fade and gain.

### Capture (AR-11, MI-7)

Armed or monitored inputs keep the last 5 minutes in memory (adjustable, shown with memory use). MIDI keeps the last 30 minutes. "Capture" commits what was just played. If the transport was stopped, MIDI capture estimates tempo and downbeat and offers the three best guesses.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P3-01 | Input device handling, input routing, arm, ASIO build option | RE-1 | – | 1.4 | 32 inputs at 48 kHz and 8 at 192 kHz captured without gaps |
| P3-02 | Disk writer, side files, recovery screen, disk-full handling | RE-1, RE-5 | P3-01 | 1.7 | 200 random kills: every take recovers up to the last 250 ms |
| P3-03 | Latency measurement and compensation | RE-4 | P3-01 | 0.7 | Loopback clicks land within 1 sample |
| P3-04 | Monitoring and low-latency path | RE-2 | P3-01 | 0.9 | Measured path delay equals the device round trip plus at most 64 frames |
| P3-05 | Random-access reader, streaming cache, sampler streaming | – | – | 1.9 | 200 stereo streams from a SATA SSD without dropouts; output equals the in-memory version |
| P3-06 | Stretch engine: four modes, and tempo-matched browser preview | AR-5 | P3-05 | 3.0 | One hash on all targets; blind test shows no preference against the C++ original at 80–125% |
| P3-07 | Warp model, markers, warp editor, tempo detection for one clip | AR-5 | P3-06 | 1.6 | Marker positions play within 1 ms of the grid |
| P3-08 | Punch, pre-roll, loop recording, takes | RE-3 | P3-02, P3-03 | 1.5 | 20 loop passes give 20 aligned takes |
| P3-09 | Take lanes, swipe comping, grouped comps | AR-4 | P3-08 | 1.7 | A comp from 5 takes has no clicks; undo works per swipe |
| P3-10 | Clip editing: fades, crossfades, gain line, reverse | AR-2 | P3-05 | 1.6 | Null test: split and rejoin equals the original |
| P3-11 | Razor, ripple, time operations, linked groups | AR-3 | P3-10 | 1.9 | Random edit sequences keep all model rules and undo exactly |
| P3-12 | Transients, slicing, audio quantise, groove extraction | AR-6 | P3-07 | 1.7 | Onsets on the labelled drum set: F-score of at least 0.9 at 25 ms |
| P3-13 | Strip silence, normalise, batch processing | AR-13 | P3-10 | 0.7 | Batch over 1,000 clips is one undo step |
| P3-14 | MIDI recording, overdub, replace, step input | MI-8 | P3-03 | 1.4 | Recorded jitter below 1 ms against a hardware reference |
| P3-15 | Audio and MIDI capture | AR-11, MI-7 | P3-02, P3-14 | 1.0 | Correct tempo among the 3 guesses for 9 of 10 test phrases |
| P3-16 | Templates, collect-and-save, relink, unused-file clean-up | TP-6 | P3-02 | 1.1 | A collected project opens on another machine with no missing file |
| P3-17 | Overnight stress test: record, edit, kill, recover | – | P3-02, P3-11 | 1.2 | 12 hours without loss |
| P3-18 | Sessions with 3 bands or singers and at least 6 audio interfaces (person) | – | P3-09, P3-04 | 0 | Interface results published; problems fixed or listed |

## Gate procedure

1. Record 16 inputs carrying a numbered test signal for one hour while editing another track. Check every sample number for gaps.
2. Kill the engine at a random moment during a take, 20 times. Recovery must return everything but the last 250 ms.
3. Calibrate on 3 interfaces, then record a loopback of the metronome. Error is at most 1 sample.
4. Render a project with all warp modes on the four CI targets. One hash.

## Risks

- **Stretch quality is a matter of taste.** Keep the engine behind an interface, so an optional GPL Rubber Band module could be added. Its output would count as D3 and be frozen for verified exports.
- **Drivers report wrong latency.** Calibration is part of first-time setup, not hidden in settings.
