# Foundations: shared by every phase

This document defines what more than one phase relies on. The phase documents refer to it by section, for example "F4".
The reasons behind the main choices are in the [plan](../02-implementation-plan.md). Use the ZBook for current F10 checks. Reference validation is deferred until equipment and time permit.

## F1. How the phase documents work

Every phase has a task table with these columns:

| Column | Meaning |
|---|---|
| Task | `P3-07` is task 7 of phase 3. IDs never change; dropped tasks are struck through |
| Features | Catalogue IDs that the task completes. A feature split over several tasks is complete when all of them are |
| Needs | Tasks that must be finished first. Everything else can run in parallel |
| kLines | Rough thousands of lines, tests included. They add up to the plan's estimate |
| Done when | The check that closes the task |

**(person)** marks work that only people can do. It has no line count.

A task is done when all of this is true:

1. The "Done when" check runs in CI, or is recorded in `docs/results/` if it needs people or hardware.
2. New behaviour is reachable as an operation or query, and therefore from the CLI and MCP.
3. Golden hashes are unchanged, or the change has a written reason and an engine version bump.
4. New UI controls have an accessibility name, role and value.
5. Every new dependency has its licence recorded and passes `cargo deny`.

## F2. Dependencies

The table includes candidates for later phases. [Cargo.lock](../../Cargo.lock) records exact product dependencies. Phase 1 uses native WAV, RF64, AIFF and MIDI readers and a stdio MCP adapter. Symphonia 0.6.1 (MPL-2.0) decodes compressed audio and flacenc 0.5.1 (Apache-2.0) encodes FLAC. CPAL 0.18.2 (Apache-2.0) hosts live device output. See [the implementation decision](../decisions/0005-headless-studio.md).

| Need | Crate | Licence | Allowed in the D2 audio path? |
|---|---|---|---|
| UI | `egui` 0.38, `wgpu` 31, `accesskit` 0.25 (`slint` 1.19 as the alternative) | MIT/Apache (Slint: GPL-3.0 option) | Not applicable |
| Audio and MIDI I/O | `cpal` 0.18, `midir` 0.11 | Apache-2.0, MIT | Outside it |
| Plugin hosting | `clack-host` 0.2, `vst3` 0.3 | MIT/Apache | Outside it (level D3) |
| Decoding | `symphonia` 0.6 | MPL-2.0 | Only at import; the decoded PCM is stored |
| MIDI files | `midly` 0.5 | Unlicense | Yes, no floating point involved |
| Software maths | [`alujo-libm` 0.2.16](../../vendor/alujo-libm/README.md) | MIT, [upstream notices](../../vendor/alujo-libm/LICENSE.txt) | Yes |
| Offline workers | `rayon` 1.12 and `rayon-core` 1.13, with `either`, `crossbeam-deque`, `crossbeam-epoch` and `crossbeam-utils` | MIT/Apache | Offline only, with ordered reduction |
| Hashing | `blake3` 1.8 | CC0/Apache | Yes |
| Lock-free queues | `rtrb` 0.4, `crossbeam-deque` 0.8 | MIT/Apache | Yes |
| Schemas | `serde` 1, `serde_json` 1, `schemars` 1.2 | MIT/Apache, MIT/Apache, MIT | Yes, with the `float_roundtrip` feature |
| Derive support | `unicode-ident` 1 | MIT/Apache and Unicode-3.0 | Build time only |
| MCP | `rmcp` 3.17 | Apache-2.0 | Not applicable |
| Local sockets | `interprocess` 2.4 | 0BSD/Apache | Not applicable |
| Model inference | `ort` 2.0-rc | MIT/Apache | Never; output is stored (level D4) |
| FFT, resampling | `realfft` 3.5, `rubato` 5.2 | MIT, MIT/Apache | **No**, see below |
| Time-stretch | `signalsmith-stretch` 0.1 | MIT | **No**, see below |
| Loudness | `ebur128` 0.1 | MIT | **No**; used as a reference in tests |
| Scripting | `mlua` 0.12 | MIT | No; scripts only emit operations |
| Property tests | `proptest` 1.12 | MIT/Apache | Tests only |

**Libraries that would break reproducible audio.** FFT libraries normally choose different code for different CPUs, C++ libraries may use platform maths or fused multiply-add, and export normalisation feeds a loudness measurement back into the audio. So `dsp` contains its own FFT, resampler, time-stretch and loudness meter. The third-party versions are used to check them.

`shared_memory` was last updated in 2022, so `plugin-host` has its own small wrapper for shared memory instead.

## F3. Deterministic arithmetic

1. **Allowed on `f32` and `f64`:** `+ - * /`, `sqrt`, comparisons, and conversions with `as`. IEEE 754 defines these exactly.
2. **Banned by lint in `dsp`, `kernel`, `devices`:** `mul_add`; every `std` maths method (`sin`, `exp`, `powf`, `ln`, `tanh` and so on); `f32::min`, `f32::max` and `clamp` (the sign of zero is not fixed); iteration over `HashMap` or `HashSet`; reading the clock or thread ID.
3. **`dsp::math`** supplies `sin`, `cos`, `tan`, `exp`, `exp2`, `ln`, `log2`, `pow`, `tanh`, `atan2`, `min`, `max`, `clamp`. The `f32` versions compute in `f64` and round once. Target error: at most 1 ulp for `f32`. The double-precision versions use [alujo-libm](../../vendor/alujo-libm/README.md), a private copy of libm 0.2.16 with no selectable features. The UI can enable its own registry package’s architecture features independently.
4. **`dsp::simd::F32x8`** exposes only add, subtract, multiply, divide, square root, compare, select, and integer conversion. Reciprocal and reciprocal-square-root estimates are never exposed, because CPU makers return different bits. Horizontal sums use one fixed tree: `((0+1)+(2+3))+((4+5)+(6+7))`.
5. **CPU state.** Audio drivers can change rounding or subnormal flags. Every engine thread, including the device callback, sets the floating-point control register to its default on entry and restores it on exit. Debug builds check it per block.
6. **Subnormals.** Recursive filters, envelopes and delay feedback replace values below 1e-20 with zero once per block.
7. **NaN and infinity.** Each node's output is checked. Bad values become 0.0 and raise a diagnostic naming the node.
8. **Random numbers.** Philox 4x32-10. Key: project seed and node ID. Counter: event ID and draw index.
9. **Precision.** Audio between nodes is `f32`. Bus sums, filter states, phases and time are `f64`.
10. **PCM hash.** BLAKE3 over a header (sample rate, channel count, frame count as little-endian `u32`, `u32`, `u64`) followed by interleaved little-endian `f32`, with −0.0 written as +0.0. Receipts hash PCM, never container bytes, so encoder updates do not break them.

## F4. Time

| Type | Definition |
|---|---|
| `Tick(i64)` | 15,360 per quarter note |
| `Frame(i64)` | Sample position at the project rate |
| `MicroBpm(i64)` | Tempo × 1,000,000 |
| Position in text | `bar.beat.tick`, bar and beat starting at 1: `33.1.0` |
| Duration in text | `bars.beats.ticks`, starting at 0: `8.0.0` |

- **Tempo map:** ordered points `{ at: Tick, bpm: MicroBpm, curve: step | linear }`. Linear means tempo changes linearly per beat.
- **Ticks to frames:** each segment stores its start time in seconds as `f64`. Constant segments: `t = t0 + 60·beats/bpm`. Ramps: `t = t0 + (60/k)·ln(bpm(b)/bpm0)` where `k` is the tempo change per beat. When `|k|` is below 1e-9 the constant formula is used. Round half up once, at the end.
- **No accumulation:** positions are always computed from the segment start.
- **Swing and groove** are applied when notes are compiled for the engine, so stored note positions stay on the grid the user sees.

## F5. Project data model

Collections are ordered maps keyed by ID, so iteration order is always the same.

```rust
struct Project {
    id: ProjectId, name: String, seed: u64, sample_rate: u32,
    tempo: Vec<TempoPoint>, meter: Vec<MeterPoint>,
    keys: Vec<KeyPoint>,            // at, tonic, scale
    chords: Vec<ChordEvent>,        // at, length, root, quality, extensions, bass
    sections: Map<SectionId, Section>, markers: Map<MarkerId, Marker>,
    tracks: Map<TrackId, Track>, clips: Map<ClipId, Clip>,
    contents: Map<ContentId, Content>, devices: Map<DeviceId, Device>,
    lanes: Map<LaneId, AutomationLane>, sends: Map<SendId, Send>,
    assets: Map<AssetHash, AssetInfo>, origins: Map<OriginId, Origin>,
    comments: Map<String, String>,  // legacy free text
    pins: Map<CommentId, Pin>,      // target, source, text, resolved, detached
}

struct Track {
    kind: Audio | Instrument | Midi | Group | Return | Master,
    name: String, color: Rgb, order: OrderKey, parent: Option<TrackId>,
    channels: ChannelLayout,        // stereo by default, up to 64 channels
    input: Option<InputRoute>, output: OutputRoute,
    chain: Vec<DeviceId>, gain_db: f64, pan: Pan,
    mute: bool, solo: bool, solo_safe: bool, armed: bool, monitor: MonitorMode,
}

struct Clip {                       // where something plays
    track: TrackId, content: ContentId, at: Tick, length: Tick, offset: Tick,
    looped: Option<LoopRange>, gain_db: f64, transpose: i32,
    fade_in: Fade, fade_out: Fade, mute: bool, name: String, color: Option<Rgb>,
}

enum Content {                      // what plays; linked clips share one Content
    Notes { notes: Map<NoteId, Note>, cc: Map<CcKey, Curve> },
    Audio { asset: AssetHash, range: FrameRange, reverse: bool, warp: Option<Warp> },
    Automation { curve: Curve },    // phase 6
}

struct Note {
    at: Tick, length: Tick, key: u8, detune_cents: f64,
    velocity: f64, release_velocity: f64,           // 0 to 1
    expr: Map<ExprKind, Curve>,                     // pitch, pressure, timbre, gain, pan
    chance: f64, repeat: Option<Repeat>, condition: Option<Condition>,
    articulation: Option<ArticulationId>, confidence: Option<f64>, mute: bool,
}

struct Device {
    kind: Native { type_id, version } | Plugin { format, uid, version, state: AssetHash } | Rack { .. },
    params: Map<ParamId, f64>,      // natural units: dB, Hz, ms, semitones
    bypass: bool, sidechain: Option<AudioTap>, preset: Option<PresetRef>,
}

struct Origin {                     // AI-14, SR-10
    kind: Human | Recording | Import | Generated | Derived,
    parents: Vec<OriginId>, author: Author, model: Option<ModelRef>,
    seed: Option<u64>, prompt: Option<AssetHash>, licence: LicenceRef,
    contains_original_recording: bool,
}
```

**Rules**

- **IDs** have a type prefix (`trk_`, `clp_`, `cnt_`, `dev_`, `not_`). Callers may supply one matching `[a-z]{3}_[a-z0-9_]{1,24}`. Otherwise it is derived from a hash of project ID, branch ID, log position and index within the batch. The committed log always has IDs filled in.
- **`OrderKey`** is a fractional index string, so two people can reorder tracks without conflict.
- **References** are always valid. Deleting something deletes what it owns, and fails if anything else still points to it, unless `cascade` is set.
- **Deleted audio** stays in the content store until the user runs clean-up.
- **Project hash:** BLAKE3 of the canonical snapshot: JSON with sorted keys, no whitespace, shortest round-trip numbers, −0 written as 0. Timestamps, window layout and comments are not part of it.

## F6. Operations

### Batch processing

1. Parse and check the schema. Fill in IDs and defaults.
2. Compare `base` with the current revision. If it is older, compare the batch's read and write keys (entity and field) with everything written since. No overlap: rebase. Overlap: reject with `E_CONFLICT`, listing each key and who changed it.
3. Apply to a copy-on-write version of the model, operation by operation.
4. Check all model rules. Compute the diff, the inverse batch and the affected tick range.
5. Dry run: return here.
6. Append to `ops.jsonl` and flush to disk. The revision becomes visible only after the flush.
7. Send the committed batch to subscribers and compile a new graph.

One thread owns writing. Readers get immutable snapshots, so nothing waits on a lock.

### Undo

Undo adds the inverse batch to the log; history is never rewritten. `history.undo` accepts "last", "last by this author" or a batch ID. If later work depends on the batch, the reply lists what is in the way and offers to undo that too.

### Operation families

| Family | Operations | From phase |
|---|---|---|
| Project | `project.set`, `tempo.write`, `meter.write`, `key.write`, `chord.write` | 1 |
| Structure | `section.create/update/delete/move/duplicate`, `marker.create/update/delete` | 1 (model), 2 (move) |
| Tracks | `track.create/update/delete/move/duplicate`, `track.route`, `send.create/update/delete` | 1 |
| Clips | `clip.create/update/delete/move/resize/split/duplicate/link/unlink` | 1 |
| Notes | `notes.write` (replace range), `notes.add/update/delete`, `notes.transform` | 1 |
| Devices | `device.insert/remove/move/replace/update`, `preset.load/save` | 1 |
| Parameters | `param.set`, `param.automate`, `automation.clear/thin` | 1 |
| Assets | `asset.register`, `asset.relink` | 1, 3 |
| History | `history.undo/redo`, `version.name` | 1 |
| Audio editing | `clip.fade`, `clip.crossfade`, `warp.set/marker`, `range.cut/ripple/insert`, `clip.slice` | 3 |
| Recording | `record.commit`, `take.create/delete`, `comp.write` | 3 |
| Plugins | `plugin.state`, `freeze.commit/clear` | 4 |
| AI and rebuild | `branch.create/switch/merge/discard`, `comment.*`, `origin.set`, `snapshot.*`, `rebuild.state` | 5 |
| Session | `scene.*`, `slot.*`, `follow.set`, `mapping.*`, `session.commit` | 6 |
| Modulation | `mod.create/update/delete/connect`, `rack.*`, `macro.*` | 6 |

Transport, meters, auditioning and rendering are **commands**, not operations. They do not change the song and are not logged.

### Gestures

Dragging a knob sends `gesture.param` messages that the engine plays at once and nobody logs. Releasing it commits one `param.set`. If the UI disappears mid-gesture, the engine returns to the committed value after 2 seconds.

### Note text

```text
line   := bar ("|" bar)*
bar    := event (" " event)*
event  := pitches ":" length [ "@" velocity ] [ "~" ]
pitches:= "r" | pitch ("+" pitch)*          C4 = MIDI key 60
length := ("w"|"h"|"q"|"e"|"s"|"t") ["."] ["3"]    "." dotted, "3" triplet, "t" = 1/32
```

Velocity is 1–127, default 96. `~` ties to the next event of the same pitch. Each bar must add up to the time signature; otherwise the error names the bar and the missing or extra length. Anything the text cannot express uses the JSON note form.

### Errors

Every error has `code`, `path` (for example `ops[3].points[0]`), `message`, and where possible a `hint`.
Codes: `E_SCHEMA`, `E_UNKNOWN_ID`, `E_DUPLICATE_ID`, `E_RANGE`, `E_UNIT`, `E_BAR_LENGTH`, `E_CONFLICT`, `E_IN_USE`, `E_CYCLE`, `E_PERMISSION`, `E_ASSET_MISSING`, `E_LICENCE`, `E_BUSY`.

### Versioning

Each operation type has a version number. Old logs are upgraded when read by pure functions, one per version step. A corpus of old projects is kept in `tests/compat/`.

## F7. Storage

- **Atomic saves:** snapshots are written to a temporary file, flushed, then renamed. A snapshot is staged every 500 batches when no earlier snapshot is pending. Only the current lock owner publishes completed work. A dirty close writes the current revision. The durable journal covers the interval before publication.
- **Loading:** verify the complete journal chain before modifying either file. If the snapshot revision is ahead, preserve both files and report both revisions with `E_VERIFY`. Otherwise use a matching snapshot or rebuild from the journal. After successful validation, save any unterminated suffix separately before trimming it and report its location.
- **Assets:** decoded PCM in WAV or RF64, named by the hash of its PCM. Imported originals are kept as well.
- **Shared store:** a per-user cache avoids duplicate copies between projects. Collect-and-save copies everything into the project folder.
- **Locking:** a lock file with process ID and host name. A second app instance connects to the running engine instead of opening the files.
- **Git:** new projects get a `.gitattributes` that puts `assets/` in Git LFS and merges `ops.jsonl` with Alujo's own merge driver (from phase 5).

## F8. Audio kernel

### Device interface

```rust
trait Device: Send {
    fn prepare(&mut self, cfg: &PrepareConfig);       // may allocate; not on the audio thread
    fn latency(&self) -> u32;                          // frames
    fn tail(&self) -> Tail;                            // None | Frames(n) | Infinite
    fn reset(&mut self);
    fn process(&mut self, ctx: &BlockCtx, io: &mut Io, ev: &EventList);
    fn save(&self) -> StateBlob; fn restore(&mut self, s: &StateBlob);
}
```

`process` always receives 64 frames. Events carry a frame offset from 0 to 63 and are sorted by offset, then type (note-off, parameter, note-on), then ID.

### Graph compile

1. Build nodes for clip readers, instruments, effects, sends, buses and outputs.
2. Reject cycles. Feedback exists only as an explicit feedback send, which adds at least one block of delay.
3. **Delay compensation:** in topological order, `arrival(node) = max over inputs (arrival + latency)`. Each earlier input gets a delay line of the difference. Sidechains count as inputs. Automation and note events are shifted by the same amount.
4. Assign buffers by lifetime so finished ones are reused.
5. Produce a flat task list with dependency counts.
6. Keep the state of unchanged devices by moving it to the new graph by device ID.

The new graph reaches the audio thread through a queue and is swapped at a block boundary. The old one goes back through another queue and is freed elsewhere. Changes that would click are crossfaded over 10 ms, during live playback only.

### Running it

- Worker threads take ready tasks from work-stealing queues. Each task writes only its own buffers, and buses sum in ID order, so thread timing cannot change the result.
- Worker count is physical performance cores minus one, adjustable. Threads use the platform's real-time audio priority.
- A device buffer that is not a multiple of 64 goes through a small FIFO, which adds at most 63 frames. The reported latency includes it.
- **Parameters:** automation is evaluated every 16 frames and interpolated linearly in between. Unautomated changes are smoothed over 5 ms unless the parameter is stepped.
- **Voices:** stolen in fixed order: released and quietest first, then oldest, then lowest ID.

### Two kinds of partial render

| Mode | Method | Promise |
|---|---|---|
| Exact | Start at bar 1, or from a saved engine state at the last checkpoint | The slice hashes the same as in a full render |
| Quick | Start 4 bars early with note chasing | Close, not identical; labelled "approximate" |

Live playback from the middle of a song follows quick-mode rules. Verified exports are always exact.

## F9. Processes and communication

| Process | Owns | Talks through |
|---|---|---|
| `alujo-engine` | Project, log, graph, audio device | Local socket; shared memory for meters |
| `alujo` (UI) | Windows, a read-only copy of the project | Same |
| `alujo-plugin-host` (several) | Plugin instances and their windows | Shared-memory audio plus a control socket |
| `alujo-worker` (several) | AI models | Local socket; results through the content store |
| `alujo mcp` | MCP over stdio or localhost HTTP | Client of the engine |

- **Transport:** named pipes on Windows, Unix sockets elsewhere, restricted to the current user.
- **Protocol:** length-prefixed JSON-RPC 2.0 with a version handshake. Clients subscribe and receive committed batches in order, plus the project hash every 100 batches to detect a copy that has drifted.
- **Meters:** a shared-memory ring with one slot per track and 60 updates per second. Loss is harmless.
- **CLI:** `alujo render song/` runs the engine inside the CLI process. With `--connect` it uses the running engine.
- **Crashes:** if the UI dies, audio continues for as long as the user has set. If the engine dies, the UI restarts it and reloads from the log. Plugin host failures are covered in phase 4.

## F10. Performance budgets (*proposed*)

The owner chose the HP ZBook Fury 16 G9 (16 cores, 64 GB, Intel UHD and RTX A5500 Laptop) for current testing on 30 December 2026. Record [results](../results/phase0/zbook.md) with the actual GPU, load and workload. Use Intel UHD for the integrated graphics check. Keep the proposed budgets below and the separate 8-core, 16 GB integrated-graphics target. Choose the exact model and repeat the tests when equipment and time permit. The deferral does not block desktop development.

| Item | Budget |
|---|---|
| UI frame | 8 ms |
| 100-track, 10,000-note project opens | 3 s |
| Edit to audible change during playback | 50 ms |
| Commit of a 100-operation batch | 20 ms |
| Audio load at 50 tracks, 48 kHz, 128 frames | 60% of the deadline, worst case over 30 minutes |
| Offline render of the same project | 20× real time |
| Engine memory without audio | 300 MB |

## F11. Verified export receipt

```json
{
  "format": 1,
  "engine": "1.0.0",
  "project_hash": "b3:…", "log_head": "rev_02210",
  "settings": { "rate": 48000, "bits": 24, "dither": "tpdf", "range": ["1.1.0", "97.1.0"] },
  "outputs": [ { "name": "master", "pcm_hash": "b3:…", "lufs_i": -14.0, "true_peak_dbtp": -1.0 } ],
  "stored_inputs": [ { "asset": "b3:…", "kind": "frozen_plugin", "source": "dev_pad" } ],
  "unverified": [],
  "models": [ { "name": "…", "weights_hash": "b3:…", "licence": "…" } ],
  "original_recordings": []
}
```

`alujo verify <receipt>` replays the log, renders, and compares. If `unverified` is not empty, the export is not called verified.

## F12. Repository rules

- `time`, `model`, `ops`, `store`, `dsp`, `kernel` and `analysis` are MIT or Apache-2.0 and must not depend on GPL code. CI checks this.
- Commit sign-off is required. Each crate names a human owner in `CODEOWNERS`.
- Design decisions go in `docs/decisions/NNNN-title.md`: context, decision, consequences.
- CI on every change: format, clippy, custom lints, unit tests, golden hashes on four targets, licence check. Nightly: fuzzing, soak test, benchmarks, plugin tests.
