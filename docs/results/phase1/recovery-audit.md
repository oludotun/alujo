# Project recovery and data integrity audit

**Historical baseline.** The findings below describe the pre-repair build. See [recovery fixes and verification](recovery-fixes.md) for current behaviour, the updated regression tests and recovery instructions.

1 January 2027 · Windows x64 · Base `953e60f` · [Observations](recovery-audit.json) · [Disposable probes](../../../desktop/src/recording/audit.rs)

**Preserve an untouched copy before opening or replaying a suspect project.** Both paths can write to the journal and replace a snapshot. Close writers first and retain the whole project including `ops.jsonl`, `project.json`, assets and raw recording folders. Investigate on a copy. A newer snapshot alone cannot establish which changes were committed.

This audit used the original store and recording formats. The highest priorities are preserving recovery evidence when journal and snapshot disagree and preventing acknowledgements on damaged journal history. The faults below were introduced into scratch projects. No user project was inspected or damaged.

## Reproduced findings in repair order

### 1. Opening can destroy the last surviving copy of a newer revision

The [store opener](../../../crates/store/src/store.rs) finds the last newline and truncates any suffix before validating the complete prefix. The newline is the journal commit boundary. Dropping a partly written suffix is appropriate for an ordinary interrupted append. The implementation treats a previously checkpointed record that later lost its final byte the same way.

Starting from a clean revision 1 with a confirmed revision 1 snapshot, removing only the journal's final newline left 446 bytes after the last delimiter. Opening discarded those bytes, returned revision 0 and replaced the newer snapshot. Removing the entire last record also replaced the newer snapshot. Both runs reported the generic missing or damaged snapshot warning. With a damaged complete prefix and an incomplete suffix, open returned `E_VERIFY` only after modifying the journal.

**Repair first.** Validate the complete prefix and inspect the snapshot before any truncation or replacement. Preserve conflicting files and the tail in a separate recovery copy. If a valid-looking snapshot is ahead, report both revisions and require an explicit recovery choice. Never silently promote an unterminated entry. Test that a rejected open leaves all original bytes unchanged. Test partial writes, loss of one delimiter and loss of a complete record separately.

### 2. A suspended editor can accept a new edit against damaged history

[Standalone MCP](../../../crates/cli/src/mcp.rs) releases the writer lock between requests. [Resume](../../../crates/store/src/store.rs) compares file length and the last 67 bytes with the cached terminal checksum and delimiter. That shortcut assumes all writers append correctly.

A second cooperating writer advanced revision 1 to 2. The original editor refreshed correctly, and a competing edit against the stale base returned `E_CONFLICT`. After the original editor suspended again, the probe changed a byte in the earlier revision without changing file length or the terminal record. Resume succeeded and a further edit was acknowledged. Full replay then failed with `E_VERIFY`. This is an external corruption case, distinct from normal concurrent editing.

**Repair next.** Invalidate the cached session on unexpected journal identity or metadata changes and verify the affected history before allowing another commit. A size and timestamp comparison alone cannot establish integrity. Measure any full revalidation cost against the existing agent-edit latency tests. Include a same-length change with an unchanged final record and a normal append by a cooperating writer.

### 3. Redo can restore references to missing audio

After a two-channel recording was committed and then undone, the audit removed one staged WAV from the disposable project. Asset verification at the undone head succeeded. Redo committed a revision referencing the missing file. Both immediate verification and verification after full journal replay returned `E_ASSET_MISSING`. The original RF64 take files remained intact.

[History application](../../../crates/store/src/store.rs) validates the project structure. [Media checks](../../../crates/store/src/store.rs) run separately. The [CLI replay command](../../../crates/cli/src/studio.rs) explicitly calls both. A reconstructable journal and usable media are separate properties.

**Recommended repair.** Preflight newly introduced media dependencies before publishing undo, redo and other history transitions. Check state blobs and frozen PCM as well as WAVs. Report the missing identity and leave the previous revision intact. Offer recovery from a verified source when available. Avoid rescanning unchanged audio on each fader edit.

### 4. Recording recovery can lose timing information or hide damaged takes

The [session loader](../../../desktop/src/recording/sessions.rs) treats unreadable timing metadata as absent. Replacing a completed take's timing file with incomplete JSON changed the observed latency from 73 frames to zero, with an empty warning and `interrupted=false`. Restoring the original timing file restored the 73-frame value. Removing one raw channel made the complete session disappear from the [take list](../../../desktop/src/recording/sessions.rs). The surviving channel remained on disk.

**Recommended repair.** Distinguish an active recording, absent metadata, malformed timing and missing channels. Surface a recoverable session with a reason and require explicit placement when timing is uncertain. Preserve channels and never infer alignment from a zero fallback.

### 5. A completed raw take has no independent content check

With the original timing metadata restored, the probe changed one finite sample in a 512-frame channel while preserving file length and header. The session showed no warning. Commit accepted the edited sample and the new asset verified. By contrast, modifying a published WAV later returned `E_VERIFY`.

The [writer](../../../desktop/src/recording/disk.rs) checkpoints file lengths and records the final frame count. The [staging code](../../../crates/formats/src/formats.rs) derives identity from the material it reads at placement. That protects published assets from subsequent drift but cannot establish what the writer captured earlier.

**Recommended repair.** Record per-channel content digests during writing, with a common checkpoint boundary and a final manifest. Verify before placement. For interrupted or legacy takes, explicitly identify unverified material and offer salvage of the common prefix. Measure writer overhead before enabling continuous hashing.

## Controls that worked

| Probe | Observed result |
|---|---|
| Incomplete 13-byte append | Revision 1 retained, partial suffix discarded with a warning. |
| Damaged snapshot with intact log | Revision 1 rebuilt from the journal. |
| Damaged complete record without a tail | `E_VERIFY`, original files unchanged. |
| Simultaneous writers | Second open and premature resume both returned `E_BUSY`. |
| Active writer and duplicate placement | Active recording excluded from recovery. A second placement of the committed take returned `E_RECORD`. |
| Unequal lengths and a partial sample | 512 frames on one channel, 400 frames plus two bytes on the other. Recovery kept 400 shared frames, marked the session interrupted and recorded the first unavailable frame as 400. Both raw files were retained. |

The [append path](../../../crates/store/src/store.rs) writes the full line, synchronizes it and updates the in-memory revision only on success. [Atomic publication](../../../crates/store/src/store.rs) uses a fresh temporary file, file synchronization and rename. On Unix the generic helper also synchronizes the parent directory. The playback preview callback can run before journal synchronization. A preview is not evidence of a durable commit.

## Reproduction and limits

The [baseline JSON](recovery-audit.json) matched across two consecutive runs of the original observational test. Fourteen focused assistant and recording regression tests also passed. The probe has since become an assertion-based regression test. See the [updated commands](recovery-fixes.md#reproduction) to test the repaired behaviour.

The local checks used an isolated test binary with cached dependencies, one CPU and below-normal priority. The production recording and store logic matched the base commit. No audio device, native plugin, external model, ongoing fixture or production project was used. These probes did not simulate power loss, real hardware, disk-full behaviour or network filesystems. The existing [forced termination test](../../../tools/check_recovery.py) measures acknowledged journal recovery after killing a writer. The new findings concern subsequent file damage and recovery choices. They do not establish a failure of that earlier test.
