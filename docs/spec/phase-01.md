# Phase 1: Headless studio

**Outcome:** an agent or script can make, inspect and export a complete simple song without a UI, and anyone can replay it to the same audio.
**Features:** TP-2, TP-4, TP-7, MX-3, IN-1, IN-2, IN-3, FX-1, IO-1, IO-2, IO-3, AI-1, AI-2, AI-3, AI-4, AI-5, AI-18, SR-1

**[Entry checks](phase-00.md#before-phase-1)** — Verify native graph scheduling, measured SIMD performance, live synthesis and isolated maths.

See [implementation results and open checks](../results/phase1/README.md), [operations](phase-01-ops.md), [engine controls](phase-01-engine.md) and [formats](phase-01-formats.md). The tables below remain the acceptance criteria.

## Design

### Command line

```text
alujo new <dir> [--rate 48000] [--seed N]
alujo apply <dir> <batch.json|-> [--dry-run]
alujo query <dir> <query>             alujo overview <dir>
alujo render <dir> [--range A:B] [--tracks …] [--quick] [-o out.wav]
alujo export <dir> --master --stems --lufs -14 --tp -1 --verified
alujo analyze <dir|wav>               alujo verify <receipt>
alujo replay <dir>                    alujo history <dir> | undo
alujo import <dir> <file>             alujo collect <dir>
alujo mcp <dir>                       alujo redo <dir>
alujo ops [name] [--schema]           alujo testsong --seed N
```

Every command accepts `--json`. Exit codes: 0 success, 1 invalid request, 2 conflict, 3 verification failed, 4 internal error.

### One definition for everything

A derive macro on each operation struct produces the JSON schema, the CLI help, the MCP `describe_ops` text, the reference manual page and a random-value generator for tests. Each field carries its unit, range, default and one example.

### MCP tools in this phase

`overview`, `query`, `describe_ops`, `preview`, `apply`, `render`, `analyze`, `library`. The others arrive in phase 5.

- **`overview`** fits in 1,500 tokens for a 30-track song. It includes tempo, key, form, one line per track (role, clip map by section, device chain, level) and open warnings.
- **`query`** takes `{ select, where, range, fields, limit, cursor }`. Notes come back as note text by default.
- **`render`** returns a hash, a file reference, and the main measurements, so an agent rarely needs a second call.
- **Errors** use F6 codes. Hints say what to do next, for example "bar 34 is one eighth note short".

### Measurements (`analyze`)

| Measure | Method |
|---|---|
| Loudness | ITU-R BS.1770 integrated, short-term, momentary; loudness range |
| True peak | 4× oversampled |
| Spectrum | Averaged thirds of an octave, plus tilt |
| Masking | Per pair of tracks: overlap of energy in 24 Bark bands, weighted by level |
| Stereo | Correlation, width per band, mono fold-down loss |
| Notes | Key fit, density per bar, range, simultaneous voices, repetition |
| Timing | Onset distance from the grid |

Results include plain-language findings with location, for example `{ "finding": "masking", "tracks": ["trk_bass","trk_kick"], "band_hz": [55,80], "bars": "33-41", "severity": 0.7 }`.

### Instruments

**IN-1 Subtractive synth.** 16 voices, or mono with glide.

| Block | Design | Parameters |
|---|---|---|
| Oscillators ×2 and sub | Band-limited tables, one per third of an octave, built at start-up with `dsp::math`. Pulse width from two saws | Shape, octave, semitones, cents, width, level |
| Noise | Philox, white or pink | Level, colour |
| Filter | State-variable, zero-delay feedback, 12 or 24 dB, `tanh` drive | Mode, cutoff Hz, resonance, drive, key follow |
| Envelopes ×2 | Exponential ADSR | ms, ms, dB, ms |
| LFO ×2 | Free or synced, retrigger option | Rate, shape, phase, destination, depth |
| Unison | 1 to 7 voices | Count, detune, width |

**IN-2 Multisample player.** Regions with key, velocity, round-robin, loop, tuning and envelope. 16-point windowed-sinc interpolation. Samples load fully into memory in this phase; streaming comes in phase 3. SFZ: support a published opcode list and report each ignored opcode by name. SF2: presets, instruments, zones, generators; modulators limited to velocity and mod wheel.

**IN-3 Drum machine.** Up to 128 pads. Each pad has up to 8 velocity layers, tune, decay, filter, drive, pan, choke group and optional output bus.

### Core effects (FX-1)

| Effect | Design | Latency |
|---|---|---|
| EQ | 8 bands, `f64` state-variable filters, corrected near Nyquist | 0 |
| Filter | Same core as IN-1, with envelope follower | 0 |
| Compressor | Feed-forward, log domain, soft knee, peak or RMS, sidechain with filter, 0–10 ms lookahead, mix | Lookahead |
| Gate | Hysteresis, hold, range, sidechain | Lookahead |
| Limiter | 5 ms lookahead, two-stage release, sample peak (true peak in phase 5) | 5 ms |
| Delay | Synced or ms, ping-pong, feedback filter, saturation, modulation | 0 |
| Reverb | Early reflections plus 16-line feedback network, size, decay per band, modulation | 0 |
| Saturator | 4 curves, 4× oversampling, tone, mix | Oversampler delay |
| Utility | Gain, pan, width, polarity, mono below a frequency, DC filter | 0 |

### Import and export

- **Import:** decode, store PCM, keep the original file. Convert the sample rate once, with our own resampler, at the "best" setting.
- **MIDI files:** types 0 and 1. The import report lists anything dropped.
- **Export:** WAV, RF64, AIFF, FLAC. 16 and 24-bit use triangular dither from Philox. Loudness: measure, apply gain, limit, measure again, at most 4 rounds; report the target missed instead of over-limiting.
- **Stems:** per track or group, with or without master processing. The export reports how closely the stems sum to the master.

### Replay (AI-18)

`alujo replay` creates an empty project and applies the log in order. It checks the project hash at every snapshot. AI output is read from the store; if a stored asset is missing, replay stops and names it. It never calls a model.

### Test songs with known answers (SR-1)

A seeded generator writes ordinary projects: form, chords, drum patterns, bass, chords, lead, instrument settings, mix and master. Output: project, master, dry and processed layers, notes, and all settings as JSON. Difficulty has five levels, from 3 dry tracks to 16 tracks with a limiter. Phases 5 and 8 depend on it.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P1-01 | `model`: types from F5, rules, canonical JSON, project hash | TP-7 | – | 2.2 | Random models survive a save and load with the same hash on all targets |
| P1-02 | `ops`: batch processing, rebase, diff, inverse, errors | AI-4 | P1-01 | 2.6 | 100,000 random sequences: apply then undo restores the hash; conflicts are always named |
| P1-03 | Operation macro: schema, help, docs, generators | AI-1 | P1-01 | 0.9 | Adding a field updates all five outputs with no other edit |
| P1-04 | `store`: log, snapshots, assets, locking, recovery | TP-4 | P1-02 | 1.6 | Killing the process at 1,000 random moments never loses a committed batch |
| P1-05 | Note text parser and printer | AI-3 | P1-01 | 0.5 | Print then parse is lossless for everything expressible; errors name the bar |
| P1-06 | `dsp`: FFT, windows, resampler, oversampling, delay lines, loudness and true-peak meters | – | – | 1.7 | FFT error below −120 dB; meters within 0.1 LU of `ebur128` on the EBU test files |
| P1-07 | `kernel`: full graph compiler, buffer reuse, state transfer, delay compensation | MX-3 | P1-01 | 2.3 | An impulse through 50 random routings arrives sample-aligned |
| P1-08 | Project compiler: tempo map, clips, notes, automation to events | TP-2 | P1-01, P1-07 | 1.4 | Event times match hand-computed values, ramps and loops included |
| P1-09 | IN-1 synth and 40 presets | IN-1 | P1-07 | 1.4 | Aliasing below −80 dB up to C7; presets within 6 LU of each other |
| P1-10 | IN-2 sampler, SFZ and SF2 readers | IN-2 | P1-07 | 1.7 | Reference SFZ and SF2 files play all regions correctly |
| P1-11 | IN-3 drum machine and 5 kits with clear licences | IN-3 | P1-10 | 0.7 | Choke, layers and buses covered by golden tests |
| P1-12 | FX-1 effects | FX-1 | P1-06, P1-07 | 2.7 | Frequency response within 0.1 dB of theory below 15 kHz; compressor curve within 0.2 dB |
| P1-13 | Audio and MIDI file import and export, dither, loudness loop | IO-1, IO-2, IO-3 | P1-04, P1-06, P1-12 | 1.6 | 24-bit WAV round trip is exact; loudness within 0.2 LU of target |
| P1-14 | `analysis`: all measures above, with findings | AI-5 | P1-06 | 1.5 | Planted faults (clash, clipping, phase, wrong key) are all found in test songs |
| P1-15 | CLI, including replay, receipts and verify | AI-1, AI-18 | P1-04, P1-08, P1-13 | 1.2 | A receipt made on Windows verifies on macOS ARM64 |
| P1-16 | MCP server, 8 tools | AI-2, AI-3 | P1-03, P1-05, P1-14, P1-15 | 1.4 | Passes the MCP conformance tests; overview stays under its token limit |
| P1-17 | Library index of presets and samples with tags | AI-3 | P1-04 | 0.4 | Search by role and tag returns within 50 ms for 10,000 items |
| P1-18 | Test-song generator | SR-1 | P1-09, P1-11, P1-12 | 0.8 | 1,000 songs render without warnings; answers match a separate check |
| P1-19 | Fuzzing of loaders and importers | – | P1-04, P1-10, P1-13 | 0.4 | 24 hours without a crash |

Critical path: P1-01 → P1-07 → P1-12 → P1-13 → P1-15 → P1-16. Instruments, analysis and storage can proceed in parallel.

## Gate procedure

1. Give an agent one of 5 written briefs and only the MCP server. No human edits.
2. The result must last 110–130 seconds, have at least 6 sounding tracks, a form with at least 3 different sections, no clipping, and loudness within 1 LU of the brief.
   - Use `pattern.place` on at least six tracks with a looping clip, at least two named synth presets and three different section arrangements. Report request and response token counts for the entire session, including failed calls.
   - Include a track insert, a send to a return track, moving automation and master processing. Run `alujo analyze DIR --production`. Removing each category separately must change the unnormalized stereo mix by more than −70 dBFS RMS. For automation, hold each lane at its first point. This is a signal check. The listening review covers musical quality.
3. Copy the project to a machine with another operating system and no network. `alujo replay` followed by `alujo verify` must succeed.
4. Repeat for all 5 briefs with two different models. At least 9 of 10 runs must pass without manual repair.
5. Three people listen and write down what is wrong (person). This is not part of the pass mark, but it feeds the phase 5 work.

## Risks

- **Too many tokens per song.** Track tokens and calls per run from the first day. If note text costs too much, add pattern repetition to the grammar.
- **SFZ is loosely defined.** Publish the supported opcodes instead of chasing full support.
