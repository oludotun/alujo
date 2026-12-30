# Graphite 0.2.1 review and retest

30 December 2026 · HP ZBook Fury 16 G9 · Windows · preliminary measurements

[Editing instructions](../../../desktop/WORKFLOWS.md) · [Driver settings](../../../desktop/AUDIO.md) · [Keyboard and MIDI](piano.md) · [Project sharing](../../../desktop/IPC.md)

## Does playback stop on an edit?

The final muted trial delivered all 48 updates to the callback without
an empty queue, missing frames, a queue reset or a measured callback or
feeder DSP allocation. Each project received four gain changes, four mute
toggles and four note insertions, one transaction per second through the
desktop engine's scripting bridge. The originals were left alone.

| Project | Rate | Journal round trip, median / max | Submission to callback, median / max | Estimated submission to output, median / max |
| --- | ---: | ---: | ---: | ---: |
| Empty starter | 48 kHz | 3.43 / 9.14 ms | 12.90 / 20.18 ms | 46.19 / 53.99 ms |
| Seven-track trial | 44.1 kHz | 5.74 / 34.76 ms | 15.84 / 23.94 ms | 52.09 / 60.92 ms |
| Eight-track arrangement | 44.1 kHz | 4.00 / 9.35 ms | 13.50 / 23.43 ms | 49.07 / 58.85 ms |
| 50 tracks, EQ and compression | 48 kHz | 6.51 / 9.51 ms | 14.25 / 19.11 ms | 48.06 / 53.53 ms |

The empty project contains intentional silence. All three populated projects
had zero consecutive all-zero stereo frames before the application mute.
These short runs had no late render packets. Allocation counters cover the
transfer callback and feeder pulls. They exclude plan setup, DSP workers,
drivers and foreign code outside those regions.

**The 50 ms audible-edit target is still open.** Journal time includes IPC
and disk acknowledgement. Submission timing begins when the engine sends
the committed project to playback. The clocks can overlap. The estimate
adds the driver's reported delay and the frame's position in the buffer.
It excludes pointer input, waits for the next scheduled note and the time
to finish a fade. Only a physical output test can establish audibility.
The driver delivered 441–1,036 frames at 44.1 kHz and 480–1,056 at 48 kHz.

An earlier eight-track run lost 769 frames across two underruns. A repeat before
the change was clean, so the cause remains uncertain. The feeder now holds
a larger reserve during the first quarter second on long-period drivers.
The harness captures startup counters before edits. It fails on starvation,
unapplied edits, queue resets, detected allocations or callback times over
50 ms. Output estimates are reported separately.

### Repeat on disposable copies

Run from the repository root. Use new fixture directories. Substitute
other local song folders containing at least one instrument clip as desired.

```powershell
cargo build --locked --release --manifest-path desktop/Cargo.toml --features rt-audit --examples --bin alujo-desktop
desktop/target/release/examples/soak.exe --fixture target/review-fifty
python tools/check_live_edits.py desktop/target/release/alujo-desktop.exe target/review-fifty
```

The script copies the journal, assets and originals to a temporary folder,
starts a private engine, verifies application gain is zero, then starts playback.
It leaves system volume alone. Rebuild normally before packaging.

## Changes covered by the two reviews

- **Playback.** A control worker prepares replacements and catches up to the
  running clock. The feeder preserves queued packets, transfers compatible
  state and crossfades over 10 ms. Common mixer edits update the existing graph
  with 5 ms smoothing. Independent first-level tracks run on persistent
  workers. Dependent stages keep a defined mix order. Parallel offline
  renders reuse pools by worker count. The SIMD mix path keeps each source's
  addition order and is compared with scalar output.
- **Driver boundary.** Reports, analysis and JSON assembly run separately.
  Packet consumption wakes the feeder. Windows feeder and exclusive output
  request Pro Audio scheduling. The sample-rate converter carries interpolation
  neighbours across packets. A feature gate keeps allocator instrumentation
  out of normal packages. See [audio measurements](../../../desktop/AUDIO.md).
- **Shared state.** Meter mappings have per-engine identities. The desktop
  reads frames locally between journal requests. Tests cover retaining an old
  view during restart, incomplete writes, actual engine termination and replay,
  1,000 edits from each client and conflict recovery. Linux checks the runtime
  directory. A frame header alone cannot allocate the maximum payload.
  Unsafe code is denied by default in the desktop library with narrow
  allowances for atomic mappings and Windows thread registration.
- **DSP and time.** Control segments span up to 16 frames and split at
  intervening anchors. Synced delays and synth LFOs follow tempo changes.
  The internal clock uses integer micro-BPM. Older journal decimals survive
  serialization for hash and undo compatibility. Moving sections cuts ramps
  and automation at both sides of each boundary. The Playlist, position
  display and Inspector follow the meter map and denominator.
- **Editing.** The project menu exports WAV, AIFF or FLAC. The Track menu
  moves or deletes a track with confirmation. Referenced tracks require
  cascade deletion. Selection, clipboard and multi-note edits work across
  clips. MIDI takes follow transport and loop position. Device and master
  automation expose supported continuous parameters. Waveforms account for
  clip offsets, trims, loops and reverse. Keyboard commands and pointer edits
  use a shared operation guard with user-remappable command entries.
- **Storage.** Existing lanes use `automation.splice` for changed ranges.
  Diffs carry array indices or a bounded splice. Revision zero retains the
  original full snapshot convention. Verified CLI exports keep revision and
  digest named receipts in `receipts/` and a latest alias. Older receipts
  still require the matching journal and audio. The desktop's ordinary
  stereo export does not create a verification receipt.
- **Architecture.** The project graph is in `alujo-kernel`. Model, operations,
  storage, devices, analysis and formats have separate crates. Studio exposes
  the application API. The original Phase 0 fixture remains for regression
  tests. The [GPU benchmark](piano.md) exercises persistent note buffers and
  transform changes.

## Regression evidence and limits

The default Windows release suites passed 95 workspace and 60 desktop tests.
Three additional codec checks and two GPU tests passed separately. The
scripted UI audit exercised a real child engine, nine views and 987 control
instances with zero missing names in the checked roles. It opened the export
dialog. File generation and decode were checked separately for all three
formats. The Windows archive passed the packaged engine smoke test.

The original 10 trial receipts verified 75 files. The regenerated 44.1 kHz
study verified 21 files against the unchanged Windows receipt. The separate
50-track moving-EQ benchmark has a new expected hash because coefficient
interpolation changes samples during the sweep. Its static digest is unchanged.
The new moving-EQ digest matched at 1, 2, 8, 24 and automatic worker counts.
See [the historical benchmark and version note](../phase1/render-speed.md).

The 19 generated loudness comparisons ran again. The [official test set](https://tech.ebu.ch/publications/ebu_loudness_test_set)
remains unavailable to the local downloader. The two previous loader soak
processes and the 19:36 audio soak predate this build. A separate muted
eight-hour run of the revised build is queued after the original. An eight-hour
run on shared WASAPI cannot certify a 128-frame driver period here.
Physical output timing, device removal, controller timing, monitor scaling,
listening and [producer and accessibility sessions](sessions.md) remain open.
The comparison laptop is deferred by agreement.
