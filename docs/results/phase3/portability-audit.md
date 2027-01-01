# Project portability and backup integrity

1 January 2027 · Windows x64 · production code at `17e55bc`

**For a backup, close the project and copy the entire project directory to independent storage.** Keep the original until a separate restore has passed verification. A desktop Collect copy or verified bundle is useful for transferring the current arrangement. Each creates a new project at revision zero without undo history, named versions or raw recording sessions.

**Historical results before the [four fixes and repeat drill](portability-fixes.md).** The current regression test asserts the corrected behaviour.

## Findings in priority order

1. **Compact can break offline rendering.** Removing one unused WAV changed the [freeze key](../../../crates/model/src/rules.rs) of a master plugin. The [copy](../../../desktop/src/library.rs) retained the old print, passed asset verification and then failed to render with `E_IN_USE`. The original and Collect both rendered. Until repaired, use Collect for a frozen project. Preserve dependencies or fail before publishing an invalidated print. Do not simply relabel old audio with a new key.
2. **A template can disclose audio.** This template had zero clips and zero WAV assets. Its `.freeze` file was byte-identical to the source stereo print. Plugin state also remained. Treat templates as private until reviewed. Strip prints and their references when making templates, and explicitly account for retained state and sampler media before sharing.
3. **Current verification can miss history damage.** In a separate restore, removing the only WAV after undo left the current head verifiable. Redo failed with `E_ASSET_MISSING` without advancing revision 2. Restoring the exact file allowed redo at revision 3. A backup check should verify media reachable only through history, plus unplaced takes.
4. **Verification depends on the command.** One bit was flipped independently in each file, preserving size. The store check missed a damaged retained original. In-place media collection missed damaged plugin state and print bytes. Neither check alone covers the project. Desktop Collect rejected all four damaged copies before publication. Provide a single read-only inventory and verification report that includes originals, WAVs, plugin state and prints, and distinguishes missing, damaged and stale files.

| Damaged file | Store check detected | In-place collection detected | Desktop Collect blocked |
|---|---|---|---|
| Retained original | No | Yes | Yes |
| Project WAV | Yes | Yes | Yes |
| Plugin state | Yes | No | Yes |
| Frozen audio | Yes | No | Yes |

## Restore drill

The fixture contained two synthetic RF64 takes, one placed and one unplaced, a retained original, an unused WAV, a named version, synthetic plugin metadata, opaque state and a frozen stereo print. The probe compared the closed copy against a relative-path and BLAKE3 manifest of all regular files except `.alujo.lock`. It renamed the source out of the way before reopening copies and compared master PCM hashes. All five passed current asset checks. The source manifest was unchanged.

| Result | Revision | Named versions | Raw takes | WAV assets | Master compared to source |
|---|---:|---:|---:|---:|---|
| Closed directory restore | 4 | 1 | 2 | 2 | Identical |
| Desktop Collect | 0 | 0 | 0 | 2 | Identical |
| Verified bundle | 0 | 0 | 0 | 2 | Identical |
| Compact | 0 | 0 | 0 | 1 | Render refused |
| Template | 0 | 0 | 0 | 0 | No clips, render skipped |

The directory restore matched the original project hash. Committing the unplaced take on the restore succeeded. The verified receipt still verified after a second directory rename. A render receipt covers the render and its inputs within the verifier's scope. It cannot certify omitted history or takes.

For a real restore, compare an independently saved file manifest **before opening** the restored copy. Work on a duplicate, keep the source offline, compare project identity, revision, version names and render, then exercise undo, redo and take recovery there. Retain plugin installers and licences separately. Reauthorize local integrations on the destination without putting credentials into a project archive.

## Reproduction and limits

[Probe](../../../desktop/src/library/audit.rs) · [Two identical observations](portability-audit.json)

```powershell
cargo test --locked --manifest-path desktop/Cargo.toml --target-dir target/portability-audit --bin alujo-desktop -- --exact library::audit::portability_and_backup --nocapture --test-threads=1
```

The command now runs the updated regression test. The original JSON above preserves the two pre-fix runs. This run used an isolated test binary linked to cached dependencies. No actual plugin was loaded. The test covers local relocation on one machine with the project closed for backup. It does not establish cross-machine compatibility, recovery during a live write, storage failure tolerance or plugin availability elsewhere.
