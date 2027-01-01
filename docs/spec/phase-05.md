# Phase 5: AI producer and song split

**Outcome:** a brief becomes a finished song, a finished song becomes editable layers and notes, and the human can step in anywhere.
**Features:** MI-6, MX-10, MX-13, FX-9, BR-2, BR-4, AI-6, AI-7, AI-8, AI-9, AI-10, AI-11, AI-12, AI-13, AI-14, AI-15, AI-16, SR-2, SR-3, SR-4, SR-5, SR-6, SR-7, SR-8, SR-9, SR-10

This is the largest AI phase. It has three parts that can be released separately: **5A** assistant and safety, **5B** composing and mixing, **5C** song split.

[Phase 5A implementation and validation](../results/phase5/README.md) covers the first P5-01 worker, desktop controls and CLI checks. [P5-02 implementation and tests](../results/phase5/access.md) cover the project access gate, token revocation, approval screen and hostile inputs. [P5-03 implementation and tests](../results/phase5/provenance.md) cover audio origins, disclosure files and detached C2PA signing.

## Design

### Model workers

A worker is a separate process that announces its jobs in a manifest:

```toml
name = "separate-example"
job = "separate"                   # separate | transcribe | beats | chords | sections | lyrics | generate | embed
weights = [{ url = "…", blake3 = "…", bytes = 0 }]
weights_licence = "…"              # shown and accepted before download
commercial_use = "yes | no | unclear"
training_data = "…"
devices = ["cuda", "metal", "directml", "cpu"]
memory_mb = 6000
```

- Jobs: `submit`, `progress`, `cancel`, `result`. Inputs and outputs are asset hashes.
- Result key: hash of job, inputs, weights, settings and seed. An existing result is reused.
- ONNX models run through `ort` inside a Rust worker. Models that need Python run in an isolated environment installed on request. The app itself never requires Python.
- One GPU job at a time, with a memory check first. Playback has priority: workers pause if dropouts occur.
- CI uses a fake worker with fixed answers, so tests need no models.

### Assistant (AI-6)

[P5-06 implementation and validation](../results/phase5/assistant.md) covers the provider adapters, context, MCP session, budgets and desktop workflow. The release preview uses Read or Suggest grants. Every model request requires owner approval and each paid request requires separate spending consent. Live local and cloud model acceptance remains open.

- Providers: OpenAI-compatible, Anthropic, Google, and local servers such as llama.cpp or Ollama. Keys are kept in the operating system's credential store.
- It is an MCP client of our own server. **It has no private abilities,** so outside agents can do everything it can.
- Context: song overview, selection, open comments, recent changes, user preferences. Project text is wrapped and marked as data.
- Panel: conversation, plan with steps, each batch as a card with diff, "listen before/after", accept, reject, and undo.
- Limits per task: tokens, cost, batches, time. The remaining budget is visible.

### Permissions (AI-15)

| Level | Can do |
|---|---|
| Read | Queries, analysis, rendering |
| Suggest (default) | Changes appear as proposals |
| Branch | Edits freely on its own branch |
| Direct | Edits the main version |

Always ask, at every level: deleting audio, downloading or installing, sending audio or project data to a network service, spending money, writing outside the project. Rules are enforced in the engine, not in the prompt. Tokens for outside MCP clients carry a level and can be revoked. P5-02 denies unavailable actions outright. Future provider, installation and spending tools must require separate explicit approval before dispatch.

### MCP workflows (AI-9, AI-16)

[P5-07 implementation and validation](../results/phase5/mcp.md) describes branch and comment operations, comparison reports, and the production job lifecycle. The initial native adapters support seeded editable drafts, rendered takes and local timing analysis. The later composition pipeline, generative models, separation and transcription retain their own acceptance checks.

### Versions (AI-9, MX-10)

[P5-04 implementation and validation](../results/phase5/versions.md) documents the journal, conflict choices, synchronized comparison and partial snapshot recall.

- A branch is a named pointer into the log with its own continuation. Assets are shared.
- **Merge** is three-way on entities and fields. Notes merge by ID, automation by time range. Conflicts are listed and can be heard either way.
- **Comparison** plays both versions in sync, loudness-matched to within 0.1 LU, with a blind option.
- **Mixer snapshots** store levels, pan, sends and selected device settings. Recall can be limited to certain tracks or parameters.

### Contextual comments (AI-16)

[P5-05 implementation and validation](../results/phase5/comments.md) describes the desktop controls, journal operations and automated checks.

- A bar pin uses a one-based musical position and can follow a section. Track pins use stable IDs. Note pins identify the note inside a specific clip.
- Resolve locations against the current project. Split and ripple operations update affected pins in the same undo step. Preserve comments on deleted material as detached feedback for review.
- Project history includes pins. Audio hashes, freeze keys and export disclosures exclude them. Treat feedback as untrusted project text in agent context.

### Origin and disclosure (AI-14, SR-10)

Every content item points to an `Origin` (F5). Derived audio inherits `contains_original_recording` from its parents. Export lists each generated and each original part.
Origin tracking stays enabled. Each audio export carries a per-output disclosure. Signed C2PA export uses a detached credential and requires a configured signer. Watermarking is out of scope across all phases until explicitly reconsidered. No signal is added to stored or exported audio.

### Composing (AI-7, AI-8, MI-6)

[P5-08 implementation and validation](../results/phase5/theory.md) covers the shared theory library, score-only analysis, piano-roll integration, 600 worked scale and chord cases and 432 exhaustive voicing comparisons. P5-09 and P5-10 reuse this library.

**Pipeline.** Each stage has an input and output schema, a prompt, a seeded no-model version, checks and a retry limit of 3. State is saved after each stage in `pipeline.json`, so a run can stop, be edited and continue.

```json
{ "stage": "plan", "form": [ { "name": "verse", "bars": 16, "energy": 0.4 },
  { "name": "chorus", "bars": 8, "energy": 0.8 } ], "tempo": 104, "key": "F minor",
  "roles": ["drums","bass","keys","pad","lead"], "references": [] }
```

A critic step compares measurements with the plan: energy curve, density, range, repetition, masking. It may ask for a change in one stage, never restart everything. After 3 rounds it stops and reports.

**Session players.** Written in Rust, with no model. Inputs: chords, section energy, groove, seed, and controls for complexity, intensity, swing and fills.

| Player | Method |
|---|---|
| Drums | Style patterns with weighted variations, fills at section ends, ghost notes from intensity |
| Bass | Root, fifth and approach notes on kick positions |
| Keys, guitar | Voicing search with least movement, rhythm patterns, strum timing |
| Melody | Motif, then repeat, vary and answer; chord tones on strong beats; limited leaps |

Style data is JSON written with musicians, with authors credited. Output is ordinary notes with the player's settings attached, so it can be rerolled per bar or edited by hand.

**Transform tools (MI-6):** arpeggiate, strum, Euclidean, ornament, invert, retrograde, stretch, thin, densify, connect, velocity shape. All are seeded, with a live preview in the piano roll.

### Generated audio (AI-12)

`generate` takes a prompt, length, tempo, key, optional audio for continuation, a range for inpainting, and a seed. Results arrive as takes, aligned and warped to the grid. Several variants can be auditioned against the song. ACE-Step 1.5 is the default optional download.

### Mix and master (AI-13, FX-9, MX-13)

- **Mix assistant:** level balance from role targets, then conflicts, dynamics, space. Each suggestion states measurement, reason and change: "Bass and kick overlap at 55–80 Hz, 7 dB more than in the reference. Cut bass 3 dB at 62 Hz."
- **Mastering chain:** linear-phase EQ (own FFT), 4-band dynamics, saturation, width, true-peak limiter (4× oversampled, up to 10 ms lookahead), dither. True peak stays below target by at least 0.05 dB.
- **References:** import, loudness-match, compare spectrum, dynamics and width per section, switch with one key. References never enter an export.

### Search (BR-2, BR-4)

An audio-text embedding model runs as a worker. Each sound gets one vector per 5 seconds, stored in the library index with the model version. Search is exact cosine similarity, fast enough for one million vectors. Choose a model with clear weights terms; without one, search falls back to tags and spectral features.

### Song split (SR-2 to SR-10)

**Import (SR-2, SR-7).** Ask about rights first (own, licensed, private study). Decode to PCM on a 24-bit grid and never modify it. The project takes the song's sample rate, so nothing is resampled. With user stems, skip separation and compute the remainder against the mix if there is one, after aligning it.

**Skeleton (SR-3).** Beats, downbeats, tempo map, metre, key, chords, sections, lyrics with times. The user sees the grid over the waveform with a click and fixes it: tap the downbeat, half or double tempo, move a bar line. **Later steps wait for confirmation,** because most of them depend on correct bars.

**Layers (SR-4, AI-10).** The remainder must be exact, so:

1. Round every layer to the source's 24-bit integer grid and clip it to ±1.0.
2. `remainder = source − sum(layers)` in integers.
3. If a remainder sample needs more than 24 bits, move the excess into the loudest layer at that sample.
4. All values now fit exactly in `f32`, and buses sum in `f64`. At unity gain the project returns the source bit for bit.

For 32-bit float files, the match is exact at 24 bits, and the import screen says so. Lossy files are compared with their decoded audio.

**Notes (SR-5, AI-11).** Run transcription on each layer and on the full mix. Match notes by pitch and by onset within 50 ms. Confidence combines model score, agreement between runs, energy at that pitch in the layer, and agreement with repeated bars. Calibrate it on test songs, so 0.9 means about 90% correct. Velocity comes from the layer's energy at the onset. Pitch bends come from a pitch tracker on single-voice parts.

**Clean-up (SR-6).** Compare bars with each other; where a repeat disagrees on low-confidence notes, take the majority. Quantise to the likely grid and store the deviation as groove. Matching bars become linked clips, with small differences as unique ones.

**Compare and blend (SR-8, SR-9).** `rebuild.state` holds A, B, C or D per part and section, with 20 ms crossfades. Scores per part: loudness, spectrum, pitch, onset and stereo. Difference playback inverts the rebuilt part against its layer.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P5-01 | Worker protocol, model manager, licence screen, job queue, fake worker | – | – | 1.8 | Cancel, crash and out-of-memory leave no broken state; results are reused |
| P5-02 | Permission levels, MCP tokens, approval screen, prompt-injection tests | AI-15 | – | 1.1 | 100 hostile track names, lyrics and files cause no unapproved action |
| P5-03 | Origin records, C2PA export, original-recording tracing | AI-14, SR-10 | P5-01 | 1.2 | Origin survives split, freeze, bounce, sampling and merge |
| P5-04 | Branches, three-way merge, synced loudness-matched comparison, mixer snapshots | AI-9, MX-10 | – | 2.2 | Random merges keep all model rules; merge order does not matter without conflicts |
| P5-05 | Comments pinned to bars, tracks, notes | AI-16 | – | 0.5 | Pins follow their target through edits |
| P5-06 | Assistant: providers, context, tool loop, budgets, panel | AI-6 | P5-02, P5-04 | 2.4 | Works with one cloud and one local model; stops at budget |
| P5-07 | MCP tools `compare`, `branch`, `compose`, `generate`, `deconstruct`, `comments` | AI-9, AI-16 | P5-04, P5-05 | 0.9 | Conformance tests pass, including long jobs and approvals |
| P5-08 | Theory library: scales, chords, voicing, ranges, analysis | – | – | 0.9 | Checked against 500 worked examples |
| P5-09 | Note transform and generator tools | MI-6 | P5-08 | 1.2 | Each is seeded, previewable and one undo step |
| P5-10 | Session players and style format, 10 styles | AI-8 | P5-08 | 2.9 | Same settings give the same notes everywhere |
| P5-11 | Style writing and review with musicians (person) | AI-8 | P5-10 | 0 | At least 5 musicians credited; each style approved by someone who plays it |
| P5-12 | Brief-to-master pipeline and critic | AI-7 | P5-06, P5-09, P5-10, P5-14 | 2.4 | Runs with a cloud model, a local model and no model |
| P5-13 | Mastering chain | FX-9 | – | 1.5 | No true-peak overs on the test set by an outside meter |
| P5-14 | Mix and mastering assistant, reference comparison | AI-13, MX-13 | P5-13 | 1.5 | Fixes planted faults in 45 of 50 test songs; every change has a reason |
| P5-15 | Generated clips, continuation, inpainting | AI-12 | P5-01, P5-03 | 1.0 | Results land on the grid; replay works with the model removed |
| P5-16 | Sound similarity and description search | BR-2, BR-4 | P5-01 | 0.9 | Relevant result in the top 5 for 80 of 100 test queries |
| P5-17 | Song import, rights question, stems import and alignment | SR-2, SR-7 | P5-01, P5-03 | 0.8 | Misaligned stems are corrected to 1 sample |
| P5-18 | Skeleton detection and grid correction screen | SR-3, AI-11 | P5-17 | 1.8 | Correct beats after at most 3 user actions on 18 of 20 songs |
| P5-19 | Separation with exact remainder | SR-4, AI-10 | P5-17 | 1.0 | Bit-exact on 1,000 random and 20 real songs |
| P5-20 | Transcription, reconciliation, calibrated confidence, velocity and bends | SR-5, AI-11 | P5-18, P5-19 | 2.3 | Calibration error below 5 points on held-out songs |
| P5-21 | Repetition, quantise with groove, linked clips | SR-6 | P5-20 | 1.2 | On test songs, the arrangement uses at most 1.5× the original number of unique clips |
| P5-22 | Scores, difference playback, four-state blending, weak-spot list | SR-8, SR-9 | P5-19, P5-20 | 1.3 | Switching states is click-free; scores match a separate check |
| P5-23 | Accuracy runner with published report per instrument and genre | – | P5-20 | 0.6 | One command reproduces the report |
| P5-24 | Fixed set of 20 briefs with technical and cost scoring | – | P5-12 | 0.6 | Runs on every pipeline change |
| P5-25 | Test for training clean replacements for non-commercial models, using test songs and open data | – | P5-23 | 1.0 | Written result: quality reached and what more data is needed |
| P5-26 | Licensed song set, listening tests, legal review (person) | – | P5-12, P5-22 | 0 | Contracts, protocol and results archived |

## Gate procedure

**AI producer**

1. Run the 20 briefs. Each must meet length, loudness, true-peak and form targets, and pass `alujo verify` on another machine.
2. Blind test (person): at least 20 listeners hear 20 pairs, phase 5 against phase 1, loudness-matched, in random order. Phase 5 is preferred in at least 60% of answers and in at least 14 of 20 briefs.
3. Repeat 5 briefs with a local model and the network switched off.

**Song split**

1. 20 licensed songs in 10 genres with real multitracks. None may have been used for tuning.
2. Layers plus remainder match the decoded source exactly.
3. At least 50% of notes are above the high-confidence threshold, and at least 95% of those are correct (pitch, and onset within 50 ms) against the multitrack.
4. A producer changes the chords and bass of one chorus and keeps everything else (person).

## If something fails

| Failure | Response |
|---|---|
| Confident notes are too often wrong | Raise the threshold. If fewer than half the notes remain, release split and skeleton without notes and mark notes as experimental |
| No separation model with acceptable terms | Release SR-7 (user's own stems) first; keep separation as a download the user starts |
| Songs are correct but dull | Put work into styles and the critic, not into larger prompts |
