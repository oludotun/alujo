# Phase 1 follow-up on editing, playback and arrangements

30 December 2026 · [Implementation](https://github.com/oludotun/alujo/commit/ae00d76) · [CI run](https://github.com/oludotun/alujo/actions/runs/52793859867) · [Original trials](README.md)

**All ten new arrangements passed.** Linux regenerated the same project and master hashes and verified all 85 exported files. The updated Windows renderer separately verified all 75 original trial files. The original and new songs are different compositions based on the same briefs.

## Two-model trial

A used GPT-6.3-astra and B used GPT-6.2-astra. Each model worked through all five [original briefs](README.md#what-the-two-models-made) in a fresh session. Each project started empty on Windows at 44.1 kHz, seeded by the brief number. Agents had only the [MCP client](../../../tools/gate_client.py) for composing, inspecting and exporting. No human repaired the projects.

The [updated procedure](../../spec/phase-01.md#gate-procedure) adds linked patterns and measured mix changes to the earlier requirements for duration, arrangement, loudness, clipping, track activity and replay. Each A song had seven sounding instrument tracks, each B song six. Each also had a return. Every song used patterns on all its instrument tracks. All lasted 120 seconds except A4 and B4, which lasted 115.2 seconds.

| ID | Title | Distinct sections | LUFS | True peak dBTP | Request tokens |
| --- | --- | ---: | ---: | ---: | ---: |
| A1 | Apricot Avenue | 6 | −16.02 | −1.31 | 3,311 |
| A2 | The Window Train | 6 | −18.00 | −1.31 | 2,222 |
| A3 | Flywheel | 6 | −14.08 | −1.30 | 2,367 |
| A4 | Courtyard Birds | 6 | −17.00 | −2.61 | 2,312 |
| A5 | Orbital Snow | 5 | −19.00 | −3.92 | 2,270 |
| B1 | Mango Arcade | 4 | −16.04 | −1.31 | 2,055 |
| B2 | Midnight Ferry | 4 | −18.00 | −1.30 | 1,680 |
| B3 | Pulse Orchard | 4 | −14.07 | −1.30 | 1,903 |
| B4 | The Willow Clock | 4 | −17.00 | −2.44 | 1,775 |
| B5 | Lanterns in Orbit | 3 | −19.00 | −3.80 | 2,029 |

The [complete measurements](arranged-trials.json) include clipping counts, hashes and mix differences. Every master had zero clipped frames. The largest error against the brief was 0.080 LU. The [independent meter](../../../tests/audio-reference) agreed on integrated loudness to within 0.000001 LU on all ten decoded WAVs. Loudness range differs with the time step used by each meter. Official EBU files remain outstanding.

The [original](payloads.csv) and [new](arranged-payloads.csv) compact MCP request totals were 253,067 and 21,924 tokens, a reduction of 91.3%. Result payloads fell from 48,392 to 30,660 tokens and calls from 110 to 54. The count includes retries, uses o200k_base and excludes model reasoning, prompts and protocol overhead. The briefs encouraged economical calls. The models also changed their writing strategies, so the comparison cannot isolate the effect of `pattern.place` alone.

## How the mix was checked

[The audit](../../../crates/studio/src/production.rs) renders the unnormalized stereo master, then repeats with instrument and audio inserts bypassed, sends to returns removed, automation held at initial values, and the master chain bypassed. Each comparison changes only one category. The RMS difference must exceed −70 dBFS for every category. Across ten songs the smallest changes were −50.63 dBFS for inserts, −54.47 for sends, −39.73 for automation and −45.02 for the master. Windows and Linux returned identical measurements.

The [checker](../../../tools/verify_trials.py) verifies instrument activity from the 24-bit stems and counts tracks using patterns in the journal. The section comparison uses sets of active track and content IDs, transpositions and clip gains. It can distinguish a dropout or key change. It cannot tell whether different IDs contain similar phrases, whether a change improves the mix or whether a song feels repetitive. A gain change alone can register as master processing.

### Listening impressions

A model listened to nine-second mono downmixes of the old and new masters at the same timestamps. This covers only short excerpts and cannot assess stereo width.

- **A1, 0:42.** The rubbery bass and backbeat give the high synth a clearer rhythmic answer. The repeated attacks still sound very evenly spaced.
- **B2, 0:08.** The bell notes have room to decay over the sustained low pad. The snare stands out sharply against that softer bed.
- **A5, 1:33.** The swelling upper part makes the waltz pulse clear. The rising figure repeats almost unchanged. A quieter response or a rest on the next turn would add contrast.

The three human listener reports for Phase 5 are still outstanding.

## Playback and other checks

The [live adapter](../../../crates/kernel/src/engine/graph/live.rs) and export share the project graph and its 64-frame processor. Variable-size pulls matched offline rendering at 44.1, 48 and 96 kHz. The tests include a reverb return, automation and delay compensation. Two [Windows device tests](../../../crates/cli/src/playback.rs) used `play DIR --silent --check --json` with the default output. Capture happens before muting and any device conversion.

| Input | Rate | Frames | Callbacks | Max callback time | Budget overruns | Exact offline PCM |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Seed 97 study, level 3, 8 bars | 48,000 | 768,000 | 1,600 | 2.583 ms | 0 | Yes |
| A1, full arrangement | 44,100 | 5,292,000 | 11,999 | 6.999 ms | 0 | Yes |

These runs test continuous generation from a fixed revision. They do not cover live edits, driver-level dropout detection, audible output hardware or the 30-minute reference workload.

- [Durable edits](edit-speed.md) covers faders, clip moves, the MCP round trip and remaining outliers. All 1,000 fresh Windows forced exits retained acknowledged edits. Of 726 runs with one acknowledged edit, 326 recovered one and 400 recovered both. All 274 with both acknowledged recovered both.
- [Rendering](render-speed.md) covers the 50-track workload, eight-worker comparison and shelf response. The 40 factory voices produced distinct single-note PCM hashes with a 2.528 LU span.
- [Native formats](codecs.md) covers compressed import and FLAC export. A 180-second loader smoke test with MP3, Ogg/Vorbis and FLAC seeds completed 3,491,840 mutations including the standard corpus. The [completed 24-hour runs](README.md) used earlier builds and did not exercise these native codecs.

## Reproduction

All 81 Windows release tests passed, including the three optional FFmpeg comparisons. PowerShell validated all 56 generated example operations against their schemas. The MCP SDK checks also verified that an existing client sees an edit made by a separate CLI process.

The [small public example](../../../examples/arrangement.json) exercises the same controls and passes the mix audit. See the [CLI walkthrough](../../../README.md#play-and-inspect-an-arrangement). The original trial directories and agent transcripts stay local. The following commands inspect an existing arranged corpus with the same prerequisites as the [initial trial](README.md).

```sh
node tools/count_trial_tokens.mjs --arranged
python tools/verify_trials.py --arranged
```

The second command copies only the journal, receipt and WAV files for each project into a network-disabled Ubuntu container. It replays, verifies and audits each project there. The checks ran on a Windows ZBook. Use the [ZBook baseline](../phase0/zbook.md) during Phase 2. Timing budgets remain provisional until a second laptop and time for the reference tests are available.
