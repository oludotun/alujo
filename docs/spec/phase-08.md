# Phase 8: Song rebuild

**Outcome:** split songs from phase 5 become native drum kits, instruments, effects and mix settings, with an honest score for each part.
**Features:** SR-11, SR-12, SR-13, SR-14, SR-15, SR-16

This phase contains research. Each part therefore has a simple version that must work and a better one that may fail.

## Design

### Order of work

```text
layers + notes (phase 5)
  → repeated loops and samples (SR-12)
  → drum kit (SR-11)
  → one instrument per part (SR-13)
  → effects and levels per part (SR-14)
  → master chain (SR-15)
  → joint refinement over the whole song
  → scores, weak-spot list, state per part and section (SR-16)
```

Each step commits normal operations. The user can stop, correct and continue; locked settings are never changed by later steps.

### Distance between two sounds

One function, `analysis::distance`, is used everywhere:

| Term | Measures | Starting weight |
|---|---|---|
| Multi-resolution spectrum (windows 256 to 4,096), log magnitude | Tone and time together | 0.40 |
| Mel spectrum, level-independent | General tone | 0.20 |
| Envelope in 5 bands | Attack, decay, movement | 0.20 |
| Pitch and harmonics | Tuning, vibrato | 0.10 |
| Stereo width and correlation per band | Space | 0.10 |

Weights are fitted to human similarity ratings (P8-02), not chosen by feel. Only passages where the part is clearly audible count: each frame is weighted by how confident the separation is. It uses our own FFT and maths, so searches are repeatable.

### Search engine

- **Method:** CMA-ES, a search that learns from its best candidates, with several starts. Parameters are normalised to 0–1 in their own curve. Switches and types are tried separately.
- **Candidates:** rendered in parallel, 2 to 4 seconds each, results collected in candidate order. Seeded, so the same inputs give the same answer.
- **Stops** when improvement is below 0.5% over 10 rounds or at the budget.
- **Budgets:** Quick, Normal, Thorough, defined as numbers of renders, never as time. Otherwise a faster computer would give a different result. P8-03 measures how many renders per second are realistic and sets the numbers.
- Only the best result is committed. The ten best are stored for the user to audition.

### Loops and samples (SR-12)

1. Compare every bar and half bar within a layer, allowing gain and small shifts.
2. Group matches above a threshold learned from test songs.
3. Align copies to a fraction of a sample. Combine by weighted median per frequency bin, which removes voices or hits that appear in only some copies.
4. Store one clean copy; replace the others with linked clips and gain changes.
5. If a repeat pattern shows pitch or speed changes, estimate the ratio and store it as warp settings.

### Drums (SR-11)

1. Find onsets on the drum layer and correct them against the grid.
2. Describe each hit: spectrum over time, decay, stereo position. Cluster hits. Start with kick, snare, closed and open hi-hat, clap, tom, cymbal, other.
3. Overlapping hits: explain each onset as a sum of cluster templates (non-negative fit).
4. For each cluster, build one-shots from the cleanest hits; use the phase 5 separation or templates to remove bleed. Up to 4 velocity layers and 3 round robins where the song has them.
5. Create a drum machine with pads, choke groups, velocities and pattern clips.
6. Optionally replace each pad with the closest library sound or a fitted IN-6 model. This is what state D needs.

### Instruments (SR-13)

Try four routes for each part and keep the best score, preferring the simpler one if the scores are within 3%:

| Route | Method | Good for |
|---|---|---|
| Nearest preset | Embedding search over all native presets, then 10 to 20 parameters refined | Common sounds |
| Fitted synth patch | A model proposes settings for IN-1, IN-4 and IN-5, then search | Synth bass, leads, pads |
| Sampler from the song | Cut isolated notes, tune, fill gaps by shifting up to 3 semitones | Unusual or acoustic sounds; contains original audio, so state C only |
| Recorded instrument | IN-9 instrument plus EQ and amp | Piano, bass, guitar, strings |

**Proposal model:** trained on renders of our own synths with known settings and random effects, notes and bleed. Because several settings can sound the same, it outputs several proposals. Input is sound plus the known notes. Without the model, the search starts from presets.

### Mix (SR-14)

Per part, in this order, because each step makes the next easier:

1. **Level and pan:** least squares over 1-second windows. Changes over time become automation, simplified to as few points as possible.
2. **EQ:** ratio of average spectra, smoothed, then fitted with at most 5 bands.
3. **Dynamics:** compare level distributions and attack behaviour; fit threshold, ratio, attack and release.
4. **Sidechain:** look for level dips in step with the kick; fit depth and release.
5. **Space:** decay per band from note ends; early-to-late ratio; delay times from autocorrelation, snapped to note values when close.
6. **Modulation and saturation:** tried only if the remaining difference suggests them.
7. **Shared effects:** parts with similar reverb are moved to one return.

Then all parts together are refined in small steps against the full mix. Simple results are rewarded: each extra device must lower the distance by at least 2%.

### Master chain (SR-15)

Before the final joint step, fit EQ, one bus compressor, clipper, limiter and width on the master. Clues: flat waveform tops, crest factor, level jumps. Limiting happened after the original sum, so master and part settings are refined in turn, at most 4 rounds. The UI calls this "an estimate that sounds similar".

### Full rebuild (SR-16)

A part may enter state D only if its origin tree contains no original audio. Vocals are left out, replaced by a new recording, or, after phase 10, sung by AI-17. Export in state D runs the origin check and lists the result in the receipt. It also reminds the user that the composition may still be protected.

### Showing uncertainty

Each part has a score from 0 to 100, mapped from human ratings, and a word: "very close", "similar", "rough". The weak-spot list is sorted by how audible the problem is. Every item has a suggested next step and can be sent to the assistant.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P8-01 | Rebuild job engine: steps, locks, resume, budgets | – | – | 1.8 | Stop and resume gives the same result as an uninterrupted run |
| P8-02 | Distance function; rating test with at least 20 listeners (person for the ratings) | – | – | 1.6 | Rank correlation with human ratings of at least 0.7 on unseen pairs |
| P8-03 | Seeded CMA-ES and parallel candidate rendering; speed measurement | – | P8-02 | 1.6 | Recovers known settings on simple cases; same answer at every thread count |
| P8-04 | Loop and sample recovery | SR-12 | P8-01 | 2.4 | On test songs with loops: 90% found; recovered copy at least 6 dB cleaner than a single one |
| P8-05 | Drum hits: detection, clustering, overlaps | SR-11 | P8-01 | 2.4 | Hit F-score of at least 0.85 on real multitracks for kick, snare and hi-hat |
| P8-06 | One-shot building, kit creation, library or model replacement | SR-11 | P8-03, P8-05 | 1.9 | Rebuilt kit rated "similar" or better for 15 of 20 songs |
| P8-07 | Preset and recorded-instrument matching | SR-13 | P8-03 | 1.7 | True preset in the top 5 for 80% of test songs |
| P8-08 | Training data and proposal model for three synths | SR-13 | P8-02 | 2.6 | Starting points beat preset search on unseen patches |
| P8-09 | Synth patch search | SR-13 | P8-03, P8-08 | 1.3 | Gate target for synth parts met on test songs |
| P8-10 | Sampler built from song audio | SR-13 | P8-04 | 1.2 | No clicks; tuning within 5 cents; origin recorded |
| P8-11 | Level, pan, EQ, automation | SR-14 | P8-03 | 1.8 | Level within 1 dB and pan within 10% on test songs |
| P8-12 | Dynamics, sidechain, space, shared effects | SR-14 | P8-11 | 2.2 | Decay time within 20%; sidechain found in 90% of cases that have it |
| P8-13 | Master chain and joint refinement | SR-15 | P8-12 | 1.4 | Full-mix distance falls in every round or the round is discarded |
| P8-14 | Full rebuild state, origin check, export report | SR-16 | P8-06, P8-09, P8-13 | 0.6 | A planted original sample is always detected |
| P8-15 | Rebuild screens: progress, audition of alternatives, weak-spot list | SR-16 | P8-01 | 1.7 | A new user completes a rebuild without help |
| P8-16 | Published accuracy report, extending P5-23 | – | P8-14 | 0.8 | Includes poor results, by genre and instrument |
| P8-17 | Listening tests on 20 real songs and legal review (person) | – | P8-14, P8-15 | 0 | Protocol and results archived |

**First useful release:** P8-01 to P8-07 plus P8-11. That gives kits, presets, levels and EQ without the trained model.

## Gate procedure

**Songs with known answers.** 50 new test songs, difficulty levels 2 to 4, not used for tuning.

1. Give the true layers. At least 90% of notes correct (pitch, and onset within 50 ms).
2. Synth parts: listeners do an ABX test between original and matched patch (person). For at least half the parts, results do not differ from chance at the 5% level, with at least 15 listeners and enough trials to detect 70% correct answers.

**Real songs.** 20 licensed multitrack songs, not used in training.

1. Build state D without vocals. Prepare the comparison: the same notes on General MIDI sounds with matched levels.
2. Listeners hear the original, then both versions blind, loudness-matched, and choose the closer one (person). The rebuild wins on at least 16 songs.
3. Publish all scores.

## If something fails

| Failure | Response |
|---|---|
| Proposal model does not beat preset search | Drop P8-08; the search starts from presets |
| Joint refinement does not converge | Keep the per-part results; mark the master as manual |
| Real-song gate fails | Ship states A to C and mark D as experimental |
| Rendering is too slow for useful budgets | Offer "Quick" for single parts only, and run whole songs as overnight jobs |
