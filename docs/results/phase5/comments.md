# P5-05 · Contextual comments

1 January 2027 · Windows x64 release preview · [Phase plan](../../spec/phase-05.md)

## Try it in the editor

1. Open **Comments** from the project menu or the playlist. The number beside the playlist button counts open comments.
2. Choose a target. **Bar** starts at the playhead. Enter a bar number or use **Use playhead**. **Selected track** uses the current track. For **Selected note**, select one note in the piano roll first. In a multiple selection, check the MIDI pitch and note ID displayed in the panel.
3. Type the feedback and choose **Add comment**. Open pins have amber markers on the ruler, track header or piano roll.
4. Move the clip, transpose the note or rename the track. Use **Go to** to find the current target. A note opens the piano roll and selects the note. A track pin selects its track without moving the playhead.
5. Search by text or location. Use **Edit** to change the text, **Resolve** to finish a review and **Reopen** to return it to the open list. To move feedback, choose a target at the top and click **Re-pin here** on the comment. Deleting a comment requires confirmation.

## How pins follow edits

| Target | What stays attached |
| --- | --- |
| Bar | A one-based musical bar, recalculated from the meter map. Changing tempo preserves the bar. Moving a section in the song map moves the affected bar pins. An all-track ripple shifts global pins to the bar containing their shifted start. Removing that start detaches the pin. A track-only ripple leaves global pins in place. |
| Bar within a section | **Follow section** is available when the section starts on a bar line. The pin remembers the section ID and its relative bar. Moving the section moves the pin. Shortening it can leave the pin outside the section. |
| Track | The track ID survives renaming and reordering. A duplicate starts without the original track's comments. |
| Note | The note ID belongs to a particular clip and its content. The pin follows timing and pitch changes, clip moves between tracks, splits and unlinking. A loop uses the first visible occurrence. Linked copies and duplicates do not inherit the pin. |

Trimming a note out of view preserves its identity. Extend the clip to reveal it again. Deleting the target, replacing a note with a new ID or relinking to different content leaves the text under **Detached**. Undo the edit or choose a new target and use **Re-pin here**. Copying material to a new ID does not transfer feedback automatically.

Comments are stored in the project journal and included in project copies. A template clears them. Undo and redo include automatic changes to pins in the same edit. Independent comments merge by ID. Concurrent changes to the same text or conflicting attachment choices require review. A project with no pins keeps its original serialized shape.

## CLI and agent access

Use `alujo comments SONG --open --json` to list open pins and their current locations. Omit `--open` to include resolved and legacy free-text entries. Use `alujo query SONG pins --json` for pins only. The query API supports filters and pagination. The project overview includes a count and up to six short excerpts from open pins.

Save a batch like this as `feedback.json`, substitute IDs from the project and run `alujo apply SONG feedback.json`. Each comment accepts up to 4,096 UTF-8 bytes of nonblank text.

```json
[
  {"op":"comment.create","id":"cmt_break","target":{"kind":"bar","bar":9},"text":"Leave a little space here."},
  {"op":"comment.create","id":"cmt_level","target":{"kind":"track","track":"trk_keys"},"text":"Check the keyboard level."},
  {"op":"comment.create","id":"cmt_attack","target":{"kind":"note","clip":"clp_a","note":"not_b"},"text":"Shorten this note."}
]
```

See the [operation reference](../../spec/phase-01-ops-reference.md) for the other comment operations. Existing agent read and edit permissions apply. Comment text is untrusted project data. A suggestion still needs owner approval. The [P5-07 comments tool](mcp.md) exposes pin listing and editing to authorized agents.

## Validation

The Windows release runs passed 67 core and CLI tests and 112 desktop tests. The desktop suite skipped 11 tests. The packaged editor check exercised creation, note focus, resolution, reopening and re-pinning to a track. The CLI check also covered a merge with identical audio hashes and a loop trimmed during and immediately after a note.

Strict Clippy, formatting, specification checks, the paired access and revocation check, MCP conformance, the version workflow and four-format C2PA regression checks passed. These results cover software behavior. Hands-on feedback from producers and accessibility testers remains pending.

## Reproduce the software checks

- `cargo test --release --locked -p alujo-studio --test comments` checks meter and section changes, track and chord edits, split boundaries, unlinking, deletion, re-pinning, malformed targets, undo, checkpoint recovery, branch conflicts and audio identity.
- `python -I -B tools/check_comments.py PATH_TO_ALUJO_EXE` uses a disposable project. It reopens the project between actions, verifies the export receipt and compares the WAV and provenance sidecar byte for byte before and after pinning feedback. It also checks that the receipt and sidecar exclude the comment text.
- `alujo-desktop --ui-check NEW_DIRECTORY --comments-only` uses a new project, the real engine and simulated pointer input. It leaves the temporary project available for inspection. No playback or recording is started.
