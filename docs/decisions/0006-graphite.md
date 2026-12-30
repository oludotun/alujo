# 0006 Graphite workspace and selection Inspector

Accepted on 30 December 2026.

## Context

The project owner selected the Playlist and floating Channel rack of Option A with the Graphite palette of Option B. The [native drawing decision](0002-ui.md) still applies. The workspace needs to keep a selected instrument or clip editable without permanently narrowing the Playlist.

## Decision

Keep the Browser on the left and make the right Inspector collapsible. Start it closed with a preferred width of 256 logical points. The toolbar and Alt+I toggle the same control. Dragging the divider or changing the value in F10 saves a width between 205 and 600 points. Double-clicking the divider restores the initial width. A narrow window may display less than the preferred width. The temporary constraint leaves the saved value alone.

Store visibility, width, panel placement and named layouts in the user's workspace preferences. A change of selection updates the Inspector. Opening another song preserves the workspace. Changing an Inspector value such as pan edits the project through an operation. Showing or resizing the Inspector leaves the project's journal and sound untouched.

## Consequences

The available editing area depends on the window and local settings. A collaborator can open the same song with another layout. Test both visibility states across restarts, including a resize before collapsing, and check scaling across monitors. See the [Phase 2 checks](../results/phase2/README.md).
