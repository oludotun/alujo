# Alujo: implementation plan

*Àlùjó* is a Yoruba word for a rhythmic, danceable groove. On 30 December 2026 the owner confirmed Alujo as the project name and kept the personal GitHub repository. The [name check](results/phase0/name.md) records the searches and the remaining Nigerian registry work.
Feature IDs such as `AR-4` refer to the catalogue in the [research document](01-research-and-features.md).

This document holds the decisions, the order of work and the gates. The details needed to build are in `spec/`:

- [Foundations](spec/foundations.md): data model, operations, engine, processes, storage, dependencies
- Phases [0](spec/phase-00.md), [1](spec/phase-01.md), [2](spec/phase-02.md), [3](spec/phase-03.md), [4](spec/phase-04.md), [5](spec/phase-05.md), [6](spec/phase-06.md), [7](spec/phase-07.md), [8](spec/phase-08.md), [9](spec/phase-09.md), [10](spec/phase-10.md): designs, tasks and gate procedures

Run `python docs/spec/check_spec.py` after editing them. It checks features, task dependencies and size estimates.

## 1. Goal and position

A cross-platform, open-source DAW where a human and an AI agent work on the same song with the same operations, and where any result can be **reproduced, inspected and undone**.

Four promises, in priority order:

1. **Reproducible.** A song plus its replay file rebuilds the same audio, without calling an AI model again.
2. **Equal access.** Anything the UI can do, an agent can do, and the reverse. Nothing is hidden behind either.
3. **A real instrument for humans.** The DAW is complete and pleasant with all AI switched off.
4. **Any song can be opened up.** A finished recording becomes an editable project that sounds close to the original and shows how sure it is about each part.

1.0 does not try to match every feature of four mature products. It covers phases 0 to 9 of the catalogue: compose, record, edit, perform, mix, host plugins, master, and rebuild existing songs.

## 2. What "deterministic" means here

An AI model's decisions cannot be made reliably repeatable. Hosted models vary with server load ([Thinking Machines](https://thinkingmachines.ai/blog/defeating-nondeterminism-in-llm-inference/)), and one [2026 study](https://arxiv.org/abs/2609.25624) found that in one common number format 31–100% of test problems gave different output on at least one pair of GPU types, even with greedy decoding.

So the design separates **deciding** from **doing**. The model proposes operations. The operations are recorded. Everything after that point is deterministic.

| Level | Guarantee | How |
|---|---|---|
| D1 Project | The same operation log gives the same project hash on every platform | Integer time, canonical serialisation, stable IDs |
| D2 Native audio | The same project, engine version and render settings give the same PCM hash on Windows, macOS and Linux, x86-64 and ARM64, at any thread count | Rules below |
| D3 Third-party plugins | Not guaranteed. Each plugin is tested, and unstable ones are frozen to audio | Double render and compare; frozen audio stored by content hash |
| D4 AI output | Not regenerated. The output is stored and reused | Model hash, seed, prompt, settings and result stored together |
| D5 Live input | A recorded performance replays identically | Input stored as timestamped events and audio |

A **verified export** uses only D1, D2 and stored D3–D5 material, and writes a receipt with every hash. If something unfrozen is in the song, the export says so instead of claiming to be verified.

Engine rules for D2, enforced by lint and CI:

- No platform maths functions (`sin`, `exp`, `pow`) in DSP code. Use the [private Rust maths package](../vendor/alujo-libm/README.md). Its Cargo identity and feature set are independent of UI libraries.
- No implicit or explicit fused multiply-add. Rust does not fuse by default; ban `mul_add`.
- Fixed 8-lane SIMD width on every CPU, with a scalar version that must match bit for bit.
- Fixed internal block of 64 frames, whatever the audio device asks for.
- Buses sum inputs in stable ID order, never in thread-completion order.
- Random numbers come from a counter-based generator keyed by project seed, node ID and event ID, so moving one clip does not change another.
- Subnormal numbers are handled in code, not by CPU flags. NaN is replaced at every node boundary.
- Time is 64-bit integer ticks (15,360 per quarter note). Sample positions are derived, never accumulated.
- FFT, resampling, time-stretch and loudness normalisation use our own code, because common libraries choose different code per CPU or rely on platform maths.

This is achievable: the [cochlea](https://richer-richard.github.io/cochlea/determinism.html) project reports matching hashes on x86-64 Linux and ARM64 macOS using similar rules. It is one small project's result, so phase 0 tests it before anything depends on it.

## 3. Main decisions

Starting point and licence were confirmed by the project owner on 30 December 2026.

| Decision | Choice | Why | Rejected |
|---|---|---|---|
| Starting point | New core, reusing permissive libraries | D2 has to be in the engine from the first line | **Fork Suhina:** fastest route to a UI, but determinism would be retrofitted across a fast-moving codebase. **Tracktion Engine/JUCE:** proven hosting and timeline, but its engine and edit model would limit both promises 1 and 2 |
| Language | Rust | Predictable floating point, memory safety on the audio thread, good plugin and audio crates | C++: larger audio ecosystem, more ways to break D2 |
| UI | egui on wgpu, with custom-drawn timeline and piano roll | Under 1 ms per frame in a [DAW-like benchmark](https://blog.mgechev.com/2026/12/09/gpui-vs-egui/); permissive licence; screen-reader support through AccessKit | **Web UI:** 16.6 ms per frame in the same test. **GPUI:** no released accessibility. **Slint:** strong second choice, tested in phase 0 |
| Processes | UI, engine and plugin hosts are separate processes | A plugin crash never loses the song; agents can run without a UI | Single process |
| Licence | App GPL-3.0-or-later; core libraries MIT or Apache-2.0 | GPL allows the ASIO SDK. Permissive libraries encourage reuse and keep an iPad version possible | AGPL: worth choosing instead if hosted commercial copies are a concern |
| Contributions | Sign-off (DCO), no copyright assignment | Low friction | CLA |

Add a GPL section 7 permission for loading proprietary plugins, and have a lawyer review the wording.

## 4. Architecture

```mermaid
flowchart LR
  UI[Desktop UI] --> OPS
  CLI[CLI and scripts] --> OPS
  MCP[MCP server] --> OPS
  ASSIST[In-app assistant] --> OPS
  OPS[Operation layer: validate, dry run, commit] --> LOG[(Operation log)]
  OPS --> MODEL[Project model]
  MODEL --> COMP[Graph compiler]
  COMP --> KERNEL[Audio kernel]
  KERNEL --> RT[Real-time driver]
  KERNEL --> OFF[Offline renderer]
  KERNEL <--> HOST[Plugin host processes]
  JOBS[AI model workers] --> STORE[(Content store)]
  OFF --> STORE
  STORE --> MODEL
  OFF --> AN[Analysis] --> MCP
```

The real-time driver and the offline renderer call **the same kernel**. There is no second "export engine".

### Repository layout

```text
crates/
  time/          ticks, tempo map, sample conversion
  model/         tracks, clips, notes, devices, automation
  ops/           operation types, validation, diff, undo, log
  store/         content-addressed files, project format
  dsp/           deterministic maths, filters, oscillators
  kernel/        graph compiler, scheduler, delay compensation
  devices/       built-in instruments and effects
  audio-io/      WASAPI, ASIO (optional), CoreAudio, ALSA, JACK, PipeWire
  midi-io/
  plugin-host/   separate executable, shared-memory audio
  analysis/      loudness, spectrum, key, tempo, masking
  compose/       theory, seeded generators, session players
  ai/            model workers, providers, origin records
  rebuild/       song deconstruction, sound and mix matching, scoring
  mcp/  cli/  ui/  app/
tests/golden/    reference songs and hashes
```

### Project format

A folder that works with Git, or the same content zipped as one file:

```text
song/
  manifest.toml     engine version, seed, sample rate
  snapshot.json     current state, canonical ordering
  ops.jsonl         append-only operation log
  assets/<blake3>   audio, plugin state, frozen renders, AI output
  receipts/         verified export records
```

### Real-time rules

The audio thread never allocates, locks, waits or touches the disk. Edits compile into a new graph off-thread and are swapped in at a block boundary. Disk streaming and plugin processes are read through pre-filled buffers.

## 5. The operation layer

Every change, by mouse or by agent, is an operation:

```json
{
  "base": "rev_01842",
  "author": { "kind": "agent", "name": "arranger" },
  "reason": "Lift energy into chorus 2",
  "ops": [
    { "op": "clip.create", "track": "trk_bass", "at": "33.1.0", "length": "8.0.0", "id": "clp_b2" },
    { "op": "notes.write", "clip": "clp_b2", "text": "F1:q F1:e C2:e F1:h | Ab1:h r:h" },
    { "op": "param.automate", "target": "trk_bass/filter.cutoff", "points": [["33.1.0", 400], ["37.1.0", 2200, "exp"]] }
  ]
}
```

- **Atomic:** all operations apply, or none do.
- **Checked against a revision:** if the human edited meanwhile, the batch is rebased, or rejected with the conflict named.
- **Dry run:** returns the diff, warnings and affected bars without changing anything.
- **Attributed:** undo can target "the agent's last batch" and leave human edits alone.
- **Musical units:** bars and beats, note names, decibels and hertz. Never raw 0–1 values without a unit.
- **One definition:** UI actions, CLI help, MCP schemas and documentation are generated from the same Rust types. CI fails if a UI action has no operation.

## 6. AI design

### MCP tools

Few tools with rich parameters. The openDAW MCP server registers 553 tools in full mode and defaults to 45, because [every schema costs tokens on each turn](https://github.com/secwork-hub/opendaw-mcp).

| Tool | Purpose |
|---|---|
| `overview` | Song on one page: form, tracks, key, levels, open comments |
| `query` | Read notes, clips, devices, automation or history by filter |
| `describe_ops` | Look up operations and parameters on demand |
| `preview` | Dry run with diff |
| `apply` | Commit a batch |
| `render` | Render bars or tracks, returns hash and audio reference |
| `analyze` | Loudness, true peak, spectrum, masking, key fit, density, timing |
| `compare` | Difference between two revisions or a reference track, level-matched |
| `branch` | Create, switch, merge or discard versions |
| `library` | Search sounds, presets and plugins by tag, description or similarity |
| `compose` | Run a seeded generator and return operations, not audio |
| `generate` | Run an audio model as a background job and store the result |
| `deconstruct` | Song or clip to layers, notes, chords, sections, sounds or mix settings, each with confidence. Runs as a background job |
| `comments` | Read and resolve pinned comments; ask the human a question |

Target the [2026-07-28 MCP specification](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/changelog.mdx): the Tasks extension for long renders and `input_required` results for approvals. Bind to localhost with a per-session token, and limit file access to approved folders.

### From brief to master

| Stage | Output (validated against a schema) | Automatic check |
|---|---|---|
| 1. Brief | Genre, mood, length, references, limits | Complete, no contradictions |
| 2. Song plan | Form, tempo, key, energy curve per section | Length and form match the brief |
| 3. Harmony and groove | Chord track, drum and bass patterns | Key fit, rhythmic grid |
| 4. Melody and parts | Notes per section | Range, playability, repetition |
| 5. Sound choice | Instruments and presets | Role coverage, frequency overlap |
| 6. Arrangement | Transitions, fills, automation | Energy follows the plan |
| 7. Mix | Levels, EQ, dynamics, sends | Headroom, masking, mono compatibility |
| 8. Master | Loudness and tone | LUFS and true-peak target |
| 9. Delivery | Audio, stems, receipt, disclosure | Hashes verified |

Each stage can be run by an agent, by the human, or by a seeded generator with no model at all. The human can stop at any stage, edit, and continue. Measurements catch errors, not taste: final musical judgement stays with a listener.

### From finished song to editable project

The user drops in a song. It becomes a normal project, built through the same operation layer as everything else, so each step can be reviewed, edited or undone.

| Step | Result | How |
|---|---|---|
| 1. Map | Tempo, metre, key, chords, sections, lyrics | Analysis models; the user can correct the grid before going on |
| 2. Split | Layers plus a **remainder** track | Separation models, then original minus the sum of the layers |
| 3. Transcribe | Notes on each layer, with confidence | Run on the layers and on the full mix, then reconcile. Bars that repeat are compared to correct mistakes |
| 4. Tidy | Linked clips, patterns, separate groove | Repetition detection |
| 5. Match sounds | Drum kit, sampler, preset or synth patch per part | Model proposes starting points, then a search refines them against the layer |
| 6. Match mix | Levels, pan, EQ, dynamics, space, automation, master | Same search over native devices, one layer first, then the whole song |
| 7. Check | Scores per part, plus a list of weak spots | Loudness, spectrum, pitch, timing and stereo comparison, then listening |

**Four states.** Each part and section can be in a different one, and the user can move back at any time:

| State | What it is | Promise |
|---|---|---|
| A. Split | Original audio in layers | With unchanged mix settings, layers plus remainder equal the source file exactly (at 24 bits for 32-bit float files; compared with the decoded audio for MP3 and similar) |
| B. Notes | Editable notes beside the audio | Confidence shown on every note |
| C. Hybrid | Rebuilt sound where it is good, original audio elsewhere | Similarity score per part |
| D. Rebuilt | No original audio left | Verified from the origin records |

Three design choices make this better than stems plus MIDI:

1. **The deterministic engine is the measuring tool.** Steps 5 and 6 render thousands of candidates and keep the closest. Because renders are exact and the search is seeded, the same inputs give the same rebuild. Model output from steps 1 to 3 is stored, as in level D4.
2. **The engine creates its own test answers and training data.** It can render songs whose notes, patches and mix are fully known. That gives an honest accuracy score, and a way to train models without non-commercial weights. Synthetic songs are easier than real ones, so real multitracks are always tested too.
3. **Uncertainty is visible.** Low-confidence notes are drawn differently, and the agent works through the weak spots or asks the user.

Known limits, stated in the UI:

- The original plugins, presets and exact settings cannot be known. The result is an equivalent, not the source project.
- Limiting on the master affects every layer, so a layer played alone may pump or sound thin.
- Dense guitars, stacked pads, choirs and heavy effects will need manual work.
- Vocals stay as audio in states A to C, with melody and lyrics as an editable guide. State D needs a new singer or AI-17. **The app does not clone the original singer's voice.**

**Rights handling.** On import the user records whether the song is theirs, licensed, or for private study. The original recording is traced through every split, sample and one-shot taken from it, and export lists what remains. Sending a song to an online model always asks first.

### Trust

- **Permission levels:** read only, suggest (default), edit on a branch, edit directly. Deleting audio, installing anything, network use and spending always ask.
- **Untrusted input:** track names, lyrics, metadata and imported files are data for the agent, never instructions.
- **Origin record:** each clip stores who or what made it, from which sources, with which model and licence.
- **Disclosure** uses project origin records, per-output provenance and signed [C2PA Content Credentials](https://spec.c2pa.org/specifications/specifications/2.4/music/guidance_applying_content_credential_music_assets.html) for supported audio exports. Audio watermarking is outside the project scope until explicitly reconsidered. Review disclosure obligations before release.
- **Models are optional downloads,** each showing its weights licence before installation.

## 7. Phases

Each product phase has an exit test. Phase 0 checks apply at the milestone that first depends on them. Use the owner's HP ZBook Fury 16 G9 for current hardware and performance testing. Keep [F10](spec/foundations.md#f10-performance-budgets-proposed) provisional until a second laptop and time for the tests are available. Neither that retest nor the hands-on prototype review blocks Phase 2 development.

**Hardware availability across all phases.** If a test needs hardware that is unavailable or not currently connected to this laptop, mark that check **deferred pending hardware** in the phase results. Record the missing equipment and the procedure to run when it becomes available. Continue development, including subsequent phases, and run all independent checks now. Keep the original acceptance criteria and record the physical result once tested. Simulations and software benchmarks count only toward their own checks.

### Phase 0: Prove the risky parts

No catalogue features. Three experiments and the project skeleton.

- Workspace, CI on Windows x64, Linux x64, Linux ARM64 and macOS ARM64, lint rules from section 2.
- **Determinism test:** a 60-second piece with synth, sampler, filter, compressor, reverb and tempo ramp.
- **UI test:** the same arrangement and piano roll screen in egui and Slint, 100 tracks and 10,000 notes.
- **Plugin test:** one CLAP and one VST3 plugin in a separate process. Compare plughost with clack plus the VST3 SDK.

#### When each Phase 0 check is due

| Milestone | Evidence and timing |
| --- | --- |
| **Phase 1 — headless studio** | Run a bounded graph with parallel mixing and effects. Match the saved PCM at all three rates across four targets, 1, 2, 8 and 24 workers, both arithmetic modes and all four device sizes. Measure block SIMD and full renders against scalar. Generate audio in the device callback and compare the capture with offline PCM. Keep native maths isolated in a combined UI and host build. |
| **Phase 2 — desktop** | Proceed using the [ZBook results](results/phase0/zbook.md). Measure integrated graphics for five minutes against the 8 ms p99 target. Record available [input, accessibility and scaling checks](../lab/ui-checks.md) as time permits. Keep untested devices open. |
| **Deferred hardware review** | When a suitable laptop and time are available, choose the 8-core, 16 GB integrated-graphics model, repeat the same workloads and confirm or revise F10. Keep each machine’s measurements separate. |
| **Phase 4 — plugins** | Confirm that the child is inside plugin processing when terminated. Repeat 100 times per backend across CLAP and VST3 while native playback continues. Require matching native audio and zero detected dropouts. |
| **Public launch** | Complete the trademark search, including the Nigerian registry and similarity review. Record the name decision before launch. Keep Alujo and the personal repository during development. |

The headless entry checks passed on the Phase 0 fixture. Only the first row controls entry to Phase 1. The later checks can proceed independently. See the [test procedures](spec/phase-00.md#gate-procedure), [measurements](results/phase0/README.md) and decisions on [arithmetic](decisions/0001-native-arithmetic.md), [UI rendering](decisions/0002-ui.md), [plugin hosting](decisions/0003-plugin-host.md) and [D2 scope](decisions/0004-reproducibility.md).

**If the hash gate fails:** find the offending operation first. If it cannot be fixed at acceptable speed, reduce D2 to "identical per platform" and change the public promise.

### Phase 1: Headless studio

An agent can make and export a simple, complete song with no UI.

**Features:** TP-2, TP-4, TP-7, MX-3, IN-1, IN-2, IN-3, FX-1, IO-1, IO-2, IO-3, AI-1, AI-2, AI-3, AI-4, AI-5, AI-18, SR-1

**Gate:** from a written brief, an agent produces a 2-minute song with at least 6 tracks through MCP alone. Replaying its log on another operating system, offline, gives the same PCM hash.

**Implementation status, 30 December 2026.** The headless CLI and MCP server are available. The [original song gate](results/phase1/README.md) and the [stronger arrangement trials](results/phase1/arrangements.md) each passed 10 of 10 runs, including offline replay. Future trials require linked patterns, different section arrangements and measurable insert, send, automation and master contributions. Live output and offline export now share the project graph. Track [edit latency](results/phase1/edit-speed.md) and [render throughput](results/phase1/render-speed.md) on the ZBook now and repeat on the reference laptop later. Include concurrent load because some ZBook edits exceeded 20 ms. The official EBU comparison remains open. [Two earlier builds completed 24-hour loader runs](results/phase1/README.md) on 31 December. Three listener reports will inform Phase 5. [Reference testing and human prototype checks](#when-each-phase-0-check-is-due) are deferred as needed.

### Phase 2: First usable desktop app

**Features:** TP-1, TP-3, TP-5, AR-1, AR-7, MI-1, MI-2, MI-3, MI-9, MX-1, MX-2, MX-5, MX-6, BR-1, UX-1, UX-2, UX-4, UX-12

**Gate:** a producer builds a 16-bar beat without reading documentation. Playback with 50 tracks and 128-frame buffers runs 30 minutes with no dropout on the ZBook. Repeat on the reference machine when available. Human and agent edit the same song at once with no lost changes. All controls carry accessibility labels from the start.

### Phase 3: Recording and audio editing

**Features:** TP-6, AR-2, AR-3, AR-4, AR-5, AR-6, AR-11, AR-13, MI-7, MI-8, RE-1, RE-2, RE-3, RE-4, RE-5

**Gate:** record 16 inputs for one hour with no lost samples; kill the app mid-recording and recover the take; recorded audio lands within one sample of a loopback reference after calibration.

### Phase 4: Third-party plugins

**Features:** AR-8, MX-4, PL-1, PL-2, PL-3, PL-5, PL-6, PL-7, PL-8

**Gate:** a published compatibility list of 50 popular plugins, at least 45 passing load, automate, save, restore and render. A verified export of a song with an unstable plugin reproduces from its frozen audio.

### Phase 5: AI producer and song split

**Feature development paused on 1 January 2027 after P5-08.** The immediate priority is [playback stability and repeatable validation](results/phase2/playback-stability.md). Live-model and musician acceptance remain open.

**Started 31 December 2026.** Phase 5A begins with [P5-01, the local worker queue and licence review](results/phase5/README.md). The initial release build uses a synthetic CPU worker. P5-02 covers permissions and approvals before connecting an assistant to project tools.

**Features:** MI-6, MX-10, MX-13, FX-9, BR-2, BR-4, AI-6, AI-7, AI-8, AI-9, AI-10, AI-11, AI-12, AI-13, AI-14, AI-15, AI-16, SR-2, SR-3, SR-4, SR-5, SR-6, SR-7, SR-8, SR-9, SR-10

**Gate:** 20 fixed briefs across 10 genres run from brief to master. All meet their technical targets, all replay exactly, and listeners in a blind test prefer the result to phase 1 output. The pipeline also runs with a local model and no network.

**Song split gate:** for 20 licensed songs in 10 genres, layers plus remainder match the source file exactly. At least half of all notes are marked high-confidence, and at least 95% of those are correct against the real multitrack. A producer can change the chords and bass line of a chorus and keep the rest of the recording.

### Phase 6: Performance and modulation

**Features:** TP-9, AR-10, MI-4, MI-5, MI-10, MI-14, SE-1, SE-2, SE-3, SE-4, SE-5, SE-6, SE-8, MX-7, MX-8, MX-9

**Gate:** a 30-minute live set with clip launching and a hardware controller, no dropouts, recorded into the arrangement and replayed identically.

### Phase 7: Sound

**Features:** TP-8, MI-11, IN-4, IN-5, IN-6, IN-7, IN-8, IN-9, FX-2, FX-3, FX-4, FX-5, FX-6, FX-7, BR-3

**Gate:** every device has published aliasing, noise and CPU measurements, 30 or more presets, and a blind comparison with a respected equivalent. Every shipped sample has a recorded licence.

### Phase 8: Song rebuild

Comes after phase 7 because sounds can only be matched with instruments and effects that exist.

**Features:** SR-11, SR-12, SR-13, SR-14, SR-15, SR-16

**Gate, songs with known answers:** on 50 generated songs, at least 90% of notes are correct when the true layers are given, and listeners cannot reliably tell the matched patch from the original for at least half of the synth parts.
**Gate, real songs:** on 20 licensed multitrack songs, listeners rate the full rebuild (state D, vocals excluded) closer to the original than the same notes played on stock General MIDI sounds, for at least 16 songs. All scores are published, including poor ones.
**If the real-song gate fails:** ship states A to C, and mark D as experimental.

### Phase 9: 1.0

**Features:** TP-10, MX-11, MX-14, IN-10, PL-4, IO-4, IO-8, UX-3, UX-5, UX-6, UX-7, UX-8, UX-11

**Gate:** blind users complete a song with a screen reader; DAWproject round trips with Bitwig and Cubase have a published loss report; the project format is frozen with a migration promise; signed installers on all platforms; no known data-loss bug.

### Phase 10: After 1.0

**Features:** AR-9, AR-12, MI-12, MI-13, SE-7, MX-12, MX-15, IN-11, FX-8, PL-9, IO-5, IO-6, IO-7, AI-17, UX-9, UX-10

ARA 2 (PL-9) comes first: Live 13 is adding it, and Ardour's developers warn that it needs its own threading and buffer design. Phase 3 should therefore give clips a random-access sample reader from the start.

## 8. Size and time

If I build this, writing speed is not the limit. The line counts below are rough estimates including tests. Time assumes about 12 tokens per line, three passes for rework, and my writing speed of about 7.25 seconds per 1,000 tokens.

| Phase | Lines | My writing time |
|---|---|---|
| 0 | 8,000 | 35 min |
| 1 | 27,000 | 1 h 55 min |
| 2 | 40,000 | 2 h 55 min |
| 3 | 25,000 | 1 h 50 min |
| 4 | 25,000 | 1 h 50 min |
| 5 | 33,000 | 2 h 25 min |
| 6 | 30,000 | 2 h 10 min |
| 7 | 45,000 | 3 h 15 min |
| 8 | 27,000 | 1 h 55 min |
| 9 | 25,000 | 1 h 50 min |
| **To 1.0** | **285,000** | **about 20.5 h** |
| 10 | 90,000 | 6 h 30 min |

This excludes builds, test runs and debugging against real hardware. It also excludes what only people can do: listening tests, playing the instruments, recording sessions, testing on many audio interfaces, usability sessions, legal review and signing certificates. Those will set the calendar, and I have no basis for estimating them. The same goes for the computing time needed to train any models for song rebuild.

## 9. Testing

| Layer | Test |
|---|---|
| Model | Random operation sequences: apply, undo, replay and merge must agree |
| Audio | Golden hashes on every platform for each change; a changed hash needs a written reason and an engine version bump |
| DSP quality | Aliasing, noise floor, frequency response, null tests |
| Real time | Allocation and lock detector on the audio thread; 8-hour soak test |
| Files | Fuzzing of every importer and the project loader |
| Plugins | Automated host tests on real plugins, including forced crashes |
| UI | Screenshot tests, accessibility-tree tests, frame-time budget |
| Agents | Fixed brief set scored on validity, technical targets, cost and replay |
| Song rebuild | Generated songs with known answers, plus licensed real multitracks kept out of training; accuracy reported per instrument and genre |
| Compatibility | Every released project version opens in every later version |

## 10. Main risks

| Risk | Response |
|---|---|
| Crowded field; similar projects are ahead in features | Lead with verified reproducibility and human polish. Offer the determinism and operation crates to others. Reconsider a fork at the end of phase 0 |
| Scope: every DAW feature at once | Phase gates, and the exclusion list in the research document |
| AI-made songs are correct but dull | Seeded players built with musicians, listening tests in phase 5, easy human takeover |
| Users expect a perfect copy of the original project | Four clear states, visible confidence, published accuracy, original audio always available |
| The best transcription, drum and section models are non-commercial | Optional downloads at first; train replacements on songs rendered by our own engine and on openly licensed data |
| Song rebuild is used to copy other people's music | Rights record on import, tracing of original audio, no voice cloning, legal review before release |
| Plugin compatibility never ends | Separate processes, published list, automated tests |
| Model or sample licences turn out to be unusable | Nothing bundled without a clear licence; every model replaceable |
| Large volumes of AI-written code nobody understands | Small reviewed changes, design records, tests written before DSP code, a named human owner for each crate |
| Windows audio latency on interfaces without ASIO | WASAPI exclusive mode now; [Microsoft's in-box ASIO driver](https://github.com/microsoft/low-latency-audio/) had no public release when checked |

## 11. Original sequence and current ownership

This is the short version. The full list with completion checks is in the [phase 0 spec](spec/phase-00.md).

1. Keep the [personal repository](https://github.com/oludotun/alujo). The requested domain and GitHub handle are in use. The Nigerian registry search remains open.
2. Add the GPL-3.0-or-later licence, the permissive core licences and contributor sign-off.
3. Create the Rust workspace with `time`, `dsp`, `kernel` and `cli`, plus lint rules banning platform maths and `mul_add`.
4. Add CI on the four targets, with a job that compares render hashes between them.
5. Write deterministic `sin`, `exp`, `log` and `tanh` with accuracy tests.
6. Build oscillator, filter, envelope, compressor and reverb, scalar first, then 8-lane.
7. Build the ordered multi-threaded graph scheduler.
8. Render the 60-second test piece and compare hashes. **This is the first go/no-go point.**
9. Run the UI and plugin experiments in parallel with steps 5 to 8.
10. Record the results as design decisions and update this plan.

The development machine checked on 30 December 2026 has Rust 1.95, Visual Studio Build Tools 2026 and Node 24, which covers steps 3 to 8 on Windows. LLVM (for `libclang`) and CMake are missing from the path and will be needed for ASIO and some C++ libraries.
