# P5-08 · Music theory and score analysis

1 January 2027 · Phase 5B · [Plan](../../spec/phase-05.md) · [Library](../../../crates/analysis/src/theory.rs)

## Try it in the editor

Open **Song structure** and move the playhead to a key change. Under **Key**, choose the tonic and then one of 20 scales. Under **Chord**, choose a root and one of 30 qualities. The chord lasts one bar. Both commands use the project journal.

Open **Piano roll → Scale** and choose **Highlight** or **Snap**. Enable **Follow chord track** to use the active chord, including any bass note and added intervals. In a gap the key applies. The display accounts for clip transposition. Unknown labels leave all pitches available. Use **Stamp** and **Inversion** to insert a chord. If the highest pitch would exceed MIDI 127 the shape moves down together by whole octaves. Snap can then adjust or combine notes.

## Inspect a project without rendering

Run `alujo analyze DIR --harmony --json`, substituting the project folder for DIR. An authorized MCP client can call `analyze` with `{"harmony":true}`, including with Read access. The ordinary project analysis includes the same report alongside its audio measurements. The separate production audit cannot be combined with score-only mode.

| Field | Interpretation |
| --- | --- |
| `notes.key_fit`, `key_checked` | Fraction of eligible note starts inside the declared scale, and how many were scored. Unsupported labels are excluded. A null fit means no eligible observations. |
| `harmony.declared` | Root, quality, optional bass, one-based scale degree and whether the chord belongs to the current key at its start. A chromatic root has no scale degree. |
| `harmony.chord_fit`, `chord_checked` | Fraction of eligible note starts on a declared chord tone. Overlaps use the last active event in project order. Passing tones can be intentional. |
| `harmony.bars` | The longest interval between note changes in each bar with two or more simultaneous pitch classes. Entries include position, duration, lowest MIDI note and all exact chord readings. Root-in-bass matches come first. Inversion zero is root position. An empty match list means the catalogue has no exact fit. |
| `pitch_class_ticks`, `key_candidates` under `harmony` | Duration in ticks by pitch class. At least three different classes are needed to rank major and natural minor keys. Each tick contributes 8 for the tonic, 7 for the fifth, 6 for the third, 4 for other scale tones and 0 outside. Scores rank the top three possibilities, with no probability claim. |
| `harmony.out_of_range`, `findings` | The count outside the suggested range for recognized track roles, plus up to ten examples with note IDs and octave alternatives. No pitch changes are applied automatically. |

This is symbolic analysis of unmuted pitched notes. It expands loops, respects clip boundaries, includes held notes at a trim and skips drums, zero velocity and zero chance. A note with positive chance is counted once per occurrence regardless of playback randomization. Tuning bends, sustain pedals, effects and audio-only clips are outside this analysis. The report flags truncation at one million note occurrences, 64 declared chords and 64 qualifying bars.

## Use the library

The public Rust entry points are `alujo_analysis::theory` and `alujo_studio::theory`. Pitch classes use C = 0 through B = 11. Sounding MIDI pitches run from 0 to 127, with middle C at 60. Scale degrees in the Rust `degree` and `harmonize` functions start at zero. Negative degrees descend through earlier octaves. The melodic minor collection uses its ascending form. Chord extensions in project data are semitone offsets from the root. Slash bass is an absolute pitch class.

```powershell
alujo theory list
alujo theory scale 2 dorian
alujo theory chord 11 "minor 7"
alujo theory identify "67,72,64"
alujo theory range "bass guitar"
alujo theory voice 0 major keys --bass 4 --from "52,55,60"
```

The voicing search uses one to eight ordered voices. It covers every required pitch class, honors an optional bass and allows doubling with extra voices. With `--from`, it minimizes total movement in semitones from the ordered previous pitches. Ties favor the narrowest span, then the register center and finally the lower pitch sequence. Omit `--from` for a compact first chord. Use `--voices` to set the size. Impossible combinations fail explicitly. The search enforces pitch range only. Instrument-specific fingering, string assignments, breathing and player ability still need review.

The 25 presets are editorial defaults in concert pitch. The [orchestral MIDI range reference](https://soundprogramming.net/file-formats/midi-note-ranges-of-orchestral-instruments/) informed the choice of instrumental registers. Some windows are deliberately narrower. Vocal presets are arranging suggestions. Use a custom `Range` in Rust for an individual performer. The generic `bass` role uses bass guitar and `bass voice` selects the vocal range.

## Validation

The [worked exercises](../../../crates/analysis/tests/worked_theory.rs) encode the expected results independently using successive scale steps and named chord tones. They cover 240 scale cases (20 × 12 roots) and 360 chord cases (30 × 12 roots), exceeding the plan's 500-example target. They also check each chord inversion and compare 432 three-voice transitions against exhaustive enumeration. These are automated transpositions of 50 hand-authored formulas. They do not constitute 600 separate musician reviews.

The Windows release checks passed 82 core tests and 122 desktop tests. Three additional opt-in FFmpeg checks passed separately. Eleven desktop tests requiring specialized fixtures, hardware, endurance or crash-test setups stayed skipped. The packaged CLI produced identical harmony results with and without the audio render and left the journal unchanged. All 14 MCP tools and three protocol scenarios passed, including a Read grant requesting the score report. Device-free editor checks covered keyboard editing, all nine editor views, contextual comments and both loopback assistant sessions. These checks do not establish musician acceptance or physical playback quality.

The [score tests](../../../crates/analysis/tests/harmony.rs) cover clip boundaries, modulations, ambiguous or missing labels, overlapping chords, range suggestions and report limits. The desktop regression exercises every stamp inversion at the MIDI ceiling. For the packaged CLI use [check_theory.py](../../../tools/check_theory.py) and the [MCP harness](../../../tools/check_mcp.mjs).

```powershell
cargo test --release --locked -p alujo-analysis --test worked_theory --test harmony
python -I -B tools/check_theory.py target/phase5b-theory/alujo.exe
```
