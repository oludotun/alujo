# Recovery fixes and verification

1 January 2027 · Windows x64 · Local changes based on `953e60f`

[Original audit](recovery-audit.md) · [Before](recovery-audit.json) · [After](recovery-fixes.json) · [Regression probes](../../../desktop/src/recording/audit.rs)

## What changed

| Failure | Behaviour verified on disposable projects |
| --- | --- |
| Journal damage or a newer snapshot | Both normal open and full replay returned `E_VERIFY` for a bad complete record, a bad prefix plus torn suffix, a lost final newline and a lost record. The two original files stayed byte-for-byte identical in all four cases. |
| Suspended writer | An altered byte in an earlier entry blocked resume and the next edit. A cooperating writer still advanced the session to revision 2. The stale overlapping edit returned `E_CONFLICT`. |
| Media restored by history | Redo refused damaged PCM and a missing WAV. The journal stayed at revision 2. Replay checked only the current revision in this run. [Full-history verification](../phase3/portability-fixes.md) now detects the missing WAV. Restoring the original WAV allowed redo to reach revision 3. Undo and labelled version restore also rejected missing media. Separate checks exercised missing and damaged plugin state and frozen PCM. |
| Timing and missing inputs | Missing, malformed and unexpectedly changed timing required manual review. Removing input 1 left input 2 visible. A separate non-sequential input test placed only the survivor and retained its route. A confirmation for a different set of available inputs was rejected. |
| Changed raw audio | Changing one finite float in a completed channel returned `E_VERIFY` at placement with the project still at revision 0. Changing a sample before an interrupted take's checkpoint also blocked confirmed salvage. |

## Recovering a project

Close writers and make a separate copy of the whole project before investigating damage. Keep the journal, snapshot, assets, originals and recording folders together.

- If `project.json` is ahead of the verified journal, the error reports both revisions. Restore a known matching journal from backup on a copy. To inspect only the last complete journal state, make another disposable copy and move its snapshot outside that copy before replay. This can lose later changes in the working copy. Retain the original evidence.
- With a sound journal prefix and no newer snapshot, the opener saves the unterminated bytes in `ops.uncommitted-<BLAKE3>.bin` before trimming. The 13-byte torn append retained revision 1 and the entire suffix. Protect this file as project data. A complete-looking line without its newline is never automatically committed.
- A broken snapshot with an intact journal still rebuilds. A broken complete entry requires an intact source. A valid-looking newer snapshot alone cannot prove which edits committed.
- Missing history dependencies must be restored under their original identities before retrying. Check the retained originals, recordings and backups. The store never silently substitutes audio. Ordinary fader edits do not rescan the media library.

## Recovering a recording

In **Takes and recovery**, select the take, inspect available input numbers and warnings, and set placement and latency manually if timing is uncertain. Confirm the reviewed inputs and placement to enable salvage. Refresh after replacing a file. Active recordings stay hidden. A session with a readable header and no usable inputs remains visible with placement disabled.

The version 2 [writer](../../../desktop/src/recording/disk.rs) hashes buffered little-endian PCM bytes on the disk thread. RF64 header patches are excluded. After all channels sync, it publishes `checkpoint.json` atomically. On normal close it publishes `result.json` with the final common frame count, ordered channel digests, session metadata digest, timing digest when available and any stop reason. The session digest binds the channel order and rate.

[Placement](../../../desktop/src/recording/sessions.rs) verifies the bytes as it reads the source. Listing reads metadata and preview samples only. A known checksum mismatch blocks placement even with confirmation. Earlier chunks may already have produced unreferenced content-addressed WAVs. Failed placement leaves the raw files and project revision unchanged.

The newest usable boundary per input determines what can be checked. A shorter file can fall back to a checkpoint. Audio beyond the covered boundary, legacy version 1 captures and files without usable checksums require explicit review. The unequal-length fixture recovered 400 complete shared frames and retained both raw files, including the two-byte partial sample. Timing warnings alone do not create stop markers.

## Independent review

A separate reviewer inspected the recovery code and rechecked four corrections. Undo now checks a clip restored from a retained library entry and checks newly active device state even when the same identity exists in a preset. Each channel uses its own valid digest or checkpoint. The regression fixture damages one digest and then changes the other channel beyond its checkpoint. The second channel still fails verification.

The recording panel now finishes return-WAV calibration independently of the selected take, so refreshing the list cannot leave the selector locked. Empty takes can be archived without deleting the source folder. The archive operation has a regression test. Calibration and the dialog controls were inspected in source and type-checked.

## Local verification

The isolated checks ran one at a time on one CPU at below-normal priority, with a separate temporary directory, settings, cache and build outputs. Changed crates and their dependants were rebuilt directly with Rust using cached dependencies. The playback binaries, queue and fixtures were left alone.

- Six store tests, four studio history and handoff tests, five recovery tests and five recording regressions passed. The desktop UI and shared two-client integration test type-checked. The live integration test starts an engine that probes audio devices, so it was left for a separate run.
- Focused Clippy checks with warnings denied, formatting checks, spec checks and Git whitespace checks passed.
- In 21 warm resumes with a 1 MiB journal padded with JSON whitespace and a small snapshot, the median was 1.31 ms and the maximum 2.88 ms. Resuming hashes the previous journal prefix and checks the snapshot. Cost grows with file size. Continuously locked edits update the journal digest incrementally.
- A small unpaced disk test alternated six runs per writer. Each wrote one second of 48 kHz stereo, five checkpoints, timing and a final report. Median elapsed time rose from 27.03 to 43.57 ms including sync and publication. This measures local writer cost. It cannot predict callback deadlines or sustained multichannel performance.

These checks cover accidental file damage on local storage. They do not establish protection against deliberate replacement of both data and checksums, physical power loss, a full disk, network filesystems or hardware recording. The older endurance results use earlier binaries.

## Reproduction

Run from the repository root using fresh target directories after the playback queue clears.

```powershell
cargo test --locked --target-dir target/recovery-core -p alujo-store --lib store::tests::
cargo test --locked --target-dir target/recovery-core -p alujo-studio --test edit_speed --test project
cargo test --locked --manifest-path desktop/Cargo.toml --target-dir target/recovery-desktop --lib -- recording::audit:: --nocapture --test-threads=1
cargo test --locked --manifest-path desktop/Cargo.toml --target-dir target/recovery-desktop --test shared -- recovery_commit_replicates_and_undoes_as_one_edit --exact
```

The audit now asserts the expected outcomes. Its printed JSON covers the original five probes. The additional regression cases assert their outcomes separately.
