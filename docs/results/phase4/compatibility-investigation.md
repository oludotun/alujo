# Plugin compatibility investigation

1 January 2027 · Source reviewed at `a05561b` · [Retest](revalidation.md) · [Entry-level evidence](compatibility-triage.csv)

**Keep the supplemental result at 22 of 86. All 50 commercial slots are still pending.** The largest discrepancy involves one SDK module and a difference between the two tests. It calls for a controlled comparison before changing any host behaviour or score.

The investigation below describes Windows x64 evidence at `a05561b`. The subsequent [diagnostic changes](#revised-diagnostics) have separate offline checks. No new third-party results are included.

## A hard limit on the commercial target

The [roster](gate.csv) has 50 distinct maker/product pairs across 33 makers. The [gate](../../spec/phase-04.md#gate-procedure) requires at least 45 products to pass load, play, automation, save, reopen, render and window resize. It fixes the split at 10 CLAP, 25 VST3 and 15 Audio Units. All eight status fields, including licensing, remain pending for each row.

The [scanner](../../../desktop/src/plugins.rs), [project format check](../../../crates/model/src/rules.rs) and [host](../../../plugins/host/src/main.rs) currently accept CLAP and VST3. Even if every one of those 35 slots passed, at least **10 of the 15 Audio Units** would still have to pass. Each failure among the first 35 raises that requirement by one. A green macOS build for the existing bridge cannot qualify Audio Units. Plan P4-06 and access to macOS alongside commercial authorisation. Preserve the fixed roster.

## Accounting for the 86 supplemental entries

These are 69 accepted classes and 17 blocked modules from 49 binary hashes. A module can expose multiple classes. The three project runs per entry are repetitions, not independent products.

| Standalone probe | Matched all project trials | Edit failure | Mixed | Silent | Blocked | Total |
|---|---:|---:|---:|---:|---:|---:|
| Stable | 22 | 0 | 0 | 1 | 0 | 23 |
| Varies | 1 | 0 | 3 | 0 | 0 | 4 |
| Fails | 37 | 4 | 1 | 0 | 0 | 42 |
| Blocked | 0 | 0 | 0 | 0 | 17 | 17 |
| Total | 60 | 4 | 4 | 1 | 17 | 86 |

The 22 joint passes comprise seven CLAP and 15 VST3 entries. Three of these had no eligible continuous project control. Only 13 of the 22 used the same parameter ID on both paths, with different value schedules. The two tests do not establish commercial automation or resize behaviour.

The [original](supplemental.csv) and [retest](supplemental-retest.csv) used the same file, class and binary identities. All 48 original project matches retained their PCM digest. Eleven VST3 edit failures became matches after the earlier host repair, and nine also became stable probes. Overdrive added one project match but remained variable. Tracker moved from a variable probe to a failed probe and still lacks consistent projects. The [previous investigation](revalidation.md) documents the stream and parameter-refresh changes. No new passes are claimed here.

## Why the results disagree

The [standalone probe](../../../desktop/src/plugins/repeat.rs) renders ten seconds at 48 kHz with 512-frame blocks. It picks the first exposed parameter and switches to the minimum or maximum. The edited reference receives that event at frame zero. The restore path processes a silent edit block, saves state, restarts a fresh helper, restores state, checks byte equality immediately and clears overrides before rendering. A byte mismatch ends the probe before an audio comparison. A repeatable probe can still be silent.

The [project diagnostic](../../../desktop/src/plugins/integration_matrix.rs) uses a one-second project. It selects the first continuous, non-program-list parameter when available, sets it to 37.5% of its range and automates it to 62.5%. It checkpoints, prints, replays the journal, checks state identity and prints again with project parameters and automation. It requires identical, finite, non-silent samples and the same digest across all three trials. The inputs, duration, startup and control choice all differ. A project match can coexist with a real state-only failure.

### 22 MDA effects compared a transition with an already bypassed instance

Every one of these 22 restored-audio failures comes from `mda-vst3.vst3`. Each descriptor starts with **Bypass**, ID 1651532147, default 0. The probe sends 1. The project instead uses a continuous effect control. All 22 projects matched in three trials.

The [parameter event](../../../desktop/src/plugins.rs) is placed at frame zero. The [VST3 adapter](../../../plugins/host/src/vst.rs) passes it to the processor. In the pinned [MDA processor](https://github.com/steinbergmedia/vst3_public_sdk/blob/586dc5e6c8012c3e4b01c79389375cbe96bdb1da/samples/vst/mda-vst3/source/mdaBaseProcessor.cpp#L126-L201), changing bypass arms a one-block crossfade. On [state restore](https://github.com/steinbergmedia/vst3_public_sdk/blob/586dc5e6c8012c3e4b01c79389375cbe96bdb1da/samples/vst/mda-vst3/source/mdaBaseProcessor.cpp#L332-L408), the processor assigns the saved bypass directly. The restored instance can begin dry while the edited reference is still fading. The first 512 frames alone could therefore break exact equality.

The control and different startup paths are established. The failed report discards the comparison detail when converting the mismatch to an error. The retained results cannot show whether differences end at frame 512. Do not excuse or remove that first block.

For the next comparison, start with mda Delay and mda Limiter. Preserve the existing test. In a separate comparison, give two fresh hosts identical silent preparation blocks. Set bypass before measurement in one, and restore the same edited state without overrides in the other. Report first and last unequal sample, first-block and remaining PCM hashes, and full-stream equality. Repeat on a continuous parameter chosen by ID. If only the transition differs, report transition behaviour and settled recall separately. If later samples differ, investigate persistent state loss.

### Five state-byte mismatches need a different experiment

AGain Sample Accurate selected Bypass. The MDA instruments DX10, EPiano, JX10 and Piano selected Factory Presets. All five classes matched across three project trials. The [supervisor](../../../plugins/bridge/src/supervisor.rs) restores the saved checkpoint on restart. The probe immediately saves again. The MDA processor queues parameter transfer for processing and serializes current program and values on save. A queued update could still be pending. This explanation is specific to MDA.

Retain the immediate byte check. Separately compare component and controller digests before and after one silent process block, plus audible output on identical input. Check the preset index independently. Report byte drift and PCM drift separately. The existing evidence cannot attribute these failures to the host or plugin alone.

### SyncDelay needs a longer observation window

SyncDelay was stable in the probe and silent in all three projects. Its saved descriptor starts at a whole note and the project found no eligible continuous control. The [adapter](../../../plugins/host/src/vst.rs) supplies a null process context. The pinned SDK defaults to [120 BPM](https://github.com/steinbergmedia/vst3_public_sdk/blob/586dc5e6c8012c3e4b01c79389375cbe96bdb1da/samples/vst/syncdelay/source/syncdelayprocessor.h#L54-L60), uses [four beats](https://github.com/steinbergmedia/vst3_public_sdk/blob/586dc5e6c8012c3e4b01c79389375cbe96bdb1da/samples/vst/syncdelay/source/sync.h#L35-L39) and [outputs the delayed buffer](https://github.com/steinbergmedia/vst3_public_sdk/blob/586dc5e6c8012c3e4b01c79389375cbe96bdb1da/samples/vst/syncdelay/source/syncdelayprocessor.cpp#L179-L220). The expected delay is 96,000 frames. The project ends at 48,000 frames. Keep the silent result and add a four-second impulse trial, measuring first output and a second tempo. Check tempo propagation separately from state recall.

## Remaining groups and next actions

| Mutually exclusive group | Entries | What to check after the playback queue clears |
|---|---:|---|
| Passed both | 22 | Retain as controls. Also verify that changing a parameter actually alters output. |
| MDA bypass selected | 22 | Compare the transition and matched settled conditions above. |
| Other restored audio differences | 8 | 3 Band EQ and 3 Band Splitter in both formats, plus CLAP Nekobi, DC Offset, Gain and CLAP SVF. Match parameter ID, value, initial state and stimulus. Test state alone versus explicit overrides. |
| State bytes | 5 | Split immediate and post-process component/controller state checks. |
| Variable probe | 4 | Overdrive matched the project. Bandisto, Dynamics and RezFilter were mixed. Repeat fresh hosts and preserve round-specific failure stages. |
| Processor stopped or deadline missed | 4 | TestTone, SpecMeter and Test Multiple Program Changes failed all project edits. Tracker had mixed outcomes. Capture process exit, stage, elapsed time and reply status before changing any timeout. |
| Broken pipe | 2 | CLAP Synth and CLAP ADSR matched projects. Preserve helper exit and stderr. The [reference build](validation.md) used a modified stream adapter. |
| Control failed | 1 | Advanced Tutorial failed all project edits. Record the first rejected control operation and native return value. |
| Silent project | 1 | SyncDelay needs the extended observation described above. |
| Layout or metadata | 16 | Record rejection per class and per bus. [CLAP](../../../plugins/host/src/main.rs) and [VST3](../../../plugins/host/src/vst.rs) restrict layouts. The [bridge](../../../plugins/bridge/src/supervisor.rs) gives a generic error for an empty accepted list. The earlier review identified three-channel ZamGateX2 and ZamCompX2 inputs. Do not assume the same cause for all 16. |
| Load or activation | 1 | Inspect the SDK UTF-16 example separately. Its filename alone does not establish why activation failed. |

## Evidence and reproduction

The [triage CSV](compatibility-triage.csv) is sorted by source line in the retest. Each row preserves class and binary identity, records both parameter choices and assigns one group. The selected probe parameter and target are derived from archived descriptors and the source selection rule. They are not a trace of successful processing. A blank project control means no eligible continuous parameter was recorded or the module was blocked.

The retained Windows evidence under `target/p4-recheck` includes the three suite catalogues, three packaged probe reports and nine project logs. For each of DPF, SDK and Zam, join report and project entries on file and class ID within the suite, then verify the binary digest in all rounds. Match catalogue descriptors by binary digest and class ID. Four CLAP examples reuse one class ID. Avoid joining by that ID alone. All 86 probe classifications, diagnostics, control labels and 258 project stages agreed with the saved retest. All 60 matches had concordant PCM digests across three rounds. The SDK references above correspond to the locally inspected `public.sdk` checkout at `586dc5e6`.

Improve diagnostic reporting first, run the small bypass, preset and delay comparisons, then repeat the full supplemental panel with a separate results file. Keep the original strict checks and the commercial gate intact. Plan Audio Units work separately. Do not substitute a synthetic fixture or a CI result for a commercial product trial.

## Revised diagnostics

1 January 2027, working tree after the investigation. The [probe](../../../desktop/src/plugins/repeat.rs) writes version 5 reports under a new cache identity. Previous reports remain historical. The strict result still includes frame zero, the first exposed control at an extreme and immediate byte equality on restore. A failed trial retains completed measurements. The HTML report shows the strict outcome, trial, stage, control, error and both prepared audio comparisons. Inspect `results.json` for details.

| Evidence | How to interpret it |
|---|---|
| `parameter`, `edit_changes_audio` | The control records its ID, name, default and requested value. Only two repeatable conditions support the edit comparison. Identical audio can include silence. |
| `restore` | For differing PCM, inspect the zero-based first and last unequal frames and paired first-block and remainder hashes. The report gives full-stream error in `unaligned_difference_dbfs` alongside the lag-adjusted metric. Lag estimation never shifts the strict check. A null comparison after an immediate state failure means no strict audio result. |
| `saved`, `immediate`, `after_block` | Lengths and BLAKE3 digests, split into component and controller for VST3. The follow-up records state after 512 silent frames as well as immediately after restart. Compare each instance against its own saved bytes. |
| `settled` | On a restore mismatch, repeat the edited reference in two fresh hosts. Each measured instance receives one silent preparation block. The reference takes the edit there. The restarted instance receives only the saved state and silence. A variable reference precludes a firm recall conclusion. |
| `continuous`, `with_override` | Repeat at the project control's initial value when eligible. For stable prepared references with persistent audio differences, a fresh host loads the exact same checkpoint bytes and reapplies the control during preparation. A match here can explain why explicit project overrides hide a recall issue. Neither comparison upgrades the strict result. |
| `trial`, `stage`, `helper_pid` | Locate the failed operation. Processor failures include reply status, frame and elapsed milliseconds when a status is returned. Native stderr, exit details and rejected bus layouts still require host-level investigation. |

The [project matrix](../../../desktop/src/plugins/integration_matrix.rs) keeps its one-second acceptance window. The shared continuous-control selector also excludes labels containing bypass, preset or program, even if the descriptor omits the program list. Use recorded IDs and values to check comparability with old runs. The matrix records both PCM hashes, first output above the existing threshold on either channel and state identifiers. Silent effects get two independent four-second stereo impulses with saved state and static overrides. An `impulse.first_output` of 96000 would be two seconds at 48 kHz. This remains a hypothesis for SyncDelay. The trial supplies no host tempo and cannot verify tempo following.

Six isolated Windows checks exercised synthetic first-block and later differences, component and controller separation, control selection, status reporting, strict failure preservation with prepared and override controls, and delayed output detection. No native plugin was loaded locally. After the playback queue clears, start with Delay, Limiter, a preset case and SyncDelay, then collect a fresh panel in a separate results directory. Keep the 22/86 baseline and all 50 commercial slots unchanged until new evidence is available.

A separate code review caught two risks. Generating a new checkpoint for the override arm could make different states look comparable, and a lag correction could discard an isolated first-frame error. Both were corrected. The Windows [desktop workflow](../../../.github/workflows/desktop.yml) now builds a [deliberately incorrect gain fixture](../../../plugins/state_fixture.py) and [checks its report](../../../plugins/check_drift.py). The fixture accepts the checkpoint but restores a gain of 0.75. It must fail the strict byte check, differ on prepared state-only audio and match only after the original control is reapplied. This synthetic failure is separate from the supplemental panel.
