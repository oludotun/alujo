# P5-04 · Branches and mixer snapshots

## Try a different mix

1. Open **Branches and mixer snapshots** from the project menu. The header identifies the current branch. New and existing projects start on `main` until a switch is recorded.
2. Type a new name such as **Soft vocal**, choose **Create branch**, select it in the branch list and choose **Switch**. Creation keeps the original branch active until you switch.
3. Make edits, then reopen the panel. Choose **Refresh** if the song has changed. Select **main** and choose **Compare**. Enable **Blind next comparison** beforehand to randomize the labels.
4. Stop ordinary transport playback. Click **A** or **B** to start, then click the other button to switch at the same position. **Reveal** shows which is which. **Stop comparison** stops the audition. Starting again after a stop plays from the beginning.
5. To bring your changes back, switch to **main**, select **Soft vocal**, then choose **Review merge**. The current branch receives the merge. Check each conflicting field and select **Current** or **Incoming**. Clicking a choice again clears it.
6. **Compare merge choices** plays two candidate mixes. Both include the agreed edits and your current choices. Unresolved conflicts favor the current side in one render and the incoming side in the other. Run **Review merge** again after changing choices if they affect routing. Choose **Merge into current** when satisfied. The merge is a single undoable edit. The source branch stays available.

The active branch is shared by all desktop windows connected to that project. Refresh after someone else edits. Edits based on a revision before a branch switch are rejected. Private agent branches keep their separate journals. To review one, enter a new branch name and the grant ID under **Bring in a private agent branch**. Use the ID from the owner panel and keep the secret token private. This takes a copy of the private head and switches to the new branch. Further agent edits stay in the private journal.

## Save or recall mixer settings

Enter a name and choose **Save mixer snapshot**. All devices are included by default. Use **Devices** to narrow the selection when saving.

Select a snapshot, then use **Tracks**, **Controls** and **Devices** to limit what changes. An empty selection in a menu means all. **Compare mix** previews the recall against the current project. **Recall** applies it as one undoable edit. The arrangement and automation stay in place, so active automation can override a recalled static value during playback.

Recall matches existing channels and sends by ID and checks device compatibility. It covers level, pan mode and positions, mute, solo, send settings, bypass, device parameters and saved plug-in state. It leaves the routing graph, device chains and missing channels alone. Select individual parameters without the full **Device settings** option for a partial parameter update.

## Owner CLI

Close the desktop project before using the standalone CLI. Replace `SONG` with the project folder and substitute your own IDs. Use `--json` for machine-readable results.

```powershell
alujo branch SONG list
alujo branch SONG create Vocal
alujo branch SONG switch Vocal
alujo snapshot SONG save Before --devices dev_voice
# Edit the song, then check the alternatives.
alujo compare SONG snapshot Before --tracks trk_voice --fields level,pan
alujo snapshot SONG recall Before --tracks trk_voice --fields level,pan
alujo branch SONG switch main
alujo compare SONG branch Vocal
alujo branch SONG review Vocal --json
alujo compare SONG merge Vocal
```

Review returns the common revision, source revision, current journal revision, change count and conflict paths. Pass the reviewed journal revision with `--base` to reject stale decisions. The following example assumes the review returned revision 42.

```powershell
alujo branch SONG merge Vocal --base 42 --resolve '{"/tracks/trk_voice/pan":"theirs","/tracks/trk_voice/gain_db":"ours"}'
```

Omit `--resolve` when there are no conflicts. The values `ours` and `theirs` are also accepted as global choices. A conflict at `/project` means the combined edits violate a project invariant. Choosing a side there takes that whole project. Adjust the source edits or individual choices first if both sets of changes matter. A merge with multiple independent common ancestors stops for manual reconciliation.

- `branch SONG adopt NAME --agent GRANT_ID` brings in an agent revision with a matching fork point.
- `branch SONG discard NAME` removes a named pointer. It preserves the journal and media. The current branch and `main` are protected.
- `snapshot SONG list` lists pinned revisions. `snapshot SONG delete NAME` removes a pin.
- `snapshot SONG save NAME --devices none` excludes devices. For recall, `--fields` accepts a comma-separated selection from `level`, `pan`, `mute`, `solo`, `sends`, `bypass`, `devices` and individual controls such as `param.attack`.
- CLI comparisons report measurements without opening an audio device. Desktop comparison supports listening and blind labels. The [P5-07 tools](mcp.md) expose branch operations and read-only comparison reports. Mixer snapshot management and private branch adoption remain owner controls.

## How the checks work

Branch names and snapshots pin revisions in the existing checksummed journal. A switch records the active branch and its previous head. Undo follows the selected branch's edit history. A merge records both parents. Review uses their shared history, matches notes and other entities by ID, merges independent fields, and groups changed automation points by absolute tick range. Ordered device chains are resolved as a unit. Project rules and audio origin relationships are checked before committing. A project copy that starts a new journal contains only the selected state. Preserve the full original folder to retain all branches.

Comparison renders the two project states from frame zero, pads the shorter end with silence and measures gated integrated loudness. It applies constant attenuation, checks true peaks at or below −1 dBTP and measures both results again. Playback requires a verified difference of at most 0.1 LU. Both sides use one sample clock with a 5 ms crossfade. Versions need the same sample rate. Tempo changes are heard at their original times. Silent or ungated material cannot produce a verified pair. Both renders are held in memory. Active plug-ins use the desktop print path and require working plug-ins or valid freezes.

## Reproduce the checks

The Windows release runs passed 57 core and CLI tests and 110 desktop tests. The desktop suite skipped 11 tests. Strict Clippy, formatting, specification checks, the paired access and revocation check, MCP conformance and the four-format C2PA regression checks passed.

- `cargo test --release --locked -p alujo-studio --test versions` covers 2,048 generated independent merges in both directions, field and interval conflicts, invalid routing, switching, repeated merge, undo, replay and selective recall. It checks alignment and loudness at 44.1, 48 and 96 kHz.
- `python -I -B tools/check_versions.py PATH_TO_ALUJO_EXE` checks a synthetic two-second import, shared audio, read-only comparisons, conflict resolution, snapshot undo, recovery of three interrupted branch switches and verified export. On the Windows release build the three comparison differences were below 0.001 LU.
- The desktop transport test switches sides on the same fractional clock at 48 and 96 kHz and checks for zero allocations during sample mixing. The shared engine test prepares a blind pair and inspects the revealed measurement without opening the output.
- These are software checks. Listening on physical outputs and judging switches with producers remain pending.
