# Project copy and backup fixes

1 January 2027 · Windows x64 · local changes based on `17e55bc`

[Original audit](portability-audit.md) · [Before](portability-audit.json) · [After](portability-fixes.json) · [Regression tests](../../../desktop/src/library/audit.rs)

## Choosing a copy

| Need | Use | What survives |
|---|---|---|
| Preserve work and recover takes | Close the project and copy the entire directory to independent storage | Journal, version labels, originals, project assets and raw takes |
| Transfer the current arrangement | Desktop Collect or a verified bundle | Current media, plugin state and prints, with a new history |
| Reduce a project | Compact | Removes unused media for ordinary projects. A device with frozen audio keeps the full library to preserve its dependency key. Stale active prints block publication. |
| Reuse tracks and mixer settings | Template | Clears clips and frozen audio from devices and presets. Sampler media and opaque plugin state can contain private material. Inspect before sharing. |

These changes apply to new copies. Recreate old templates from a trusted source before sharing them. For a previously broken compact copy, return to the original project and save a fresh copy. Never relabel an old print to bypass the dependency check.

## Checking a restore

With all writers closed, run the following against the source and again against the restored copy before opening it.

```powershell
alujo check-backup "D:\Projects\My Song" --json
```

The [read-only check](../../../crates/store/src/store/backup.rs) verifies every committed transition and compares an existing snapshot to its recorded revision. A missing snapshot is reported with a null revision because the journal can rebuild it. A torn journal, a contradictory snapshot or a damaged dependency returns an error without repairing anything. Compare the project hash, revision, journal checksum, media counts, raw take count and recordings hash between locations. The recordings hash binds each take ID to its verified manifest, so exchanging two complete folders with identical channel counts and durations changes the hash. Archiving a take preserves its identity. A nonempty `stale_prints` list means those devices have audio that no longer matches the arrangement. Refresh those prints before relying on an offline render.

The check verifies finalized version 2 recordings in active and archived take folders, including unplaced sessions. It checks session and timing digests, the same timing bounds as the desktop, channel headers, sizes and PCM checksums. It compares committed takes against the recorded inputs, frame count and project rate. Check `stopped_takes` for writer faults even if every saved frame is intact. A registered recording whose folder disappeared is an error. Older or interrupted sessions without sufficient evidence require separate recovery on a working copy. Retain a separate file manifest to detect omitted unregistered data, including an entire missing unplaced take. The command cannot establish a plugin licence, a working binary on another machine or consistent files during concurrent writes.

### Other verification paths

- `alujo replay` verifies the journal and its historical media. It may repair a torn append or rebuild a snapshot.
- `alujo collect` checks originals, plugin state and prints before detaching WAVs, including media referenced only by history. It can restore missing WAVs from verified cache entries. It does not replace a changed local WAV.
- Both use the [same media inventory](../../../crates/formats/src/formats/media.rs) as backup verification. They leave raw recording checks to `check-backup`. Playback and export check the selected revision, so a damaged redo-only file does not prevent playing the current project.
- Desktop copies start fresh histories. The application verifies the staged result before publishing the destination. Verified bundle receipts cover the export.

## Evidence

On the disposable project, Compact kept both WAVs and matched the original master PCM hash after relocation. A stale active print stopped the copy before publication. A separate unfrozen compact copy still removed the unused WAV. The template contained no print references or frozen files, including the saved preset. Collect and the relocated verified bundle retained identical rendered audio.

Store verification, collection, the read-only check and desktop copying each detected independent one-bit changes to the retained original, project WAV, plugin state and frozen audio. A missing redo-only WAV failed verification at revision 2. After repair, collection detached its hard link and redo reached revision 3. The current revision remained usable throughout. An isolated CLI run also restored the missing historical WAV from cache and detected a damaged history-only original.

Removing historical plugin state, frozen audio or a provenance-only original also failed the full checks while the current revision remained usable. Independent review added checks for validly hashed prints with the wrong duration or non-finite samples, swapped takes, malformed manifests, missing timing, out-of-range timing and writer errors. All four portability tests passed.

A separate restore kept both raw takes, including an unplaced one. The checker detected changes to the journal tail, snapshot, raw channel, session and timing metadata without creating a lock or changing any file. Archiving a take preserved verification. Removing a registered take folder failed verification.

```powershell
cargo test --locked --manifest-path desktop/Cargo.toml --target-dir target/portability-audit --bin alujo-desktop -- library::audit:: --nocapture --test-threads=1
```

The Windows checks used dedicated low-priority test binaries linked against cached dependencies. The recordings and plugin metadata were synthetic. No live device, external plugin, second computer or storage failure was involved.
