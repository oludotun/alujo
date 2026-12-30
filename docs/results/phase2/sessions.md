# Phase 2 hands-on checks

Use the [packaged app](../../../desktop/PACKAGING.md). Keep a copy of the original project before a test. Use a fresh local settings folder for each participant, for example by setting `ALUJO_HOME` in the launch shell. Record the commit, operating system, display scale, audio driver, input equipment and anonymised session ID. Do not put participant details, raw recordings or project paths in the public repository.

## Quick check for the owner

1. In **First beat**, click a few cells on Kick and Snare. Press Space twice to start and pause. Select Bass and press F7. Draw notes, right-click one to remove it, and undo.
2. Press **Alt+I**, then select two different clips. Confirm that the instrument, clip and device controls follow the selection. Drag the Inspector's left edge. Check its width in F10. Close the app while the Inspector is visible. Reopen it and compare the number.
3. Hide the Inspector, quit and restart. Confirm it stays hidden, then open it and check the same number again. Check that the note edits survived and that changing the workspace added no song edits to History.
4. Select a clip, drag it and press Escape before releasing. The original should still be in place. Drag it again, release, and undo once. Press Ctrl+Shift+D, edit a note in the linked copy and check both clips. Choose **Make unique** and repeat. Only the selected copy should change.
5. Open F9, adjust a fader, then open F12. Check the output device, dropouts and worst render time. Record anything you heard or any unexpected focus change. Use a test project if changing devices.

## First-use beat test

Recruit eight producers who have never used Alujo. Run this **before** showing them the quick check, shortcut list or a demonstration. Start each producer on an untouched First beat project with functioning audio. Give everyone the same instruction.

> Make a 16-bar beat with drums, bass and chords. Play the result and tell me when you are finished. You have 30 minutes. Use the app without outside instructions or documentation.

Start the clock after the brief. Record time to first sound, time to playback of a qualifying arrangement, any assistance and blockers. Record a pass only if the producer finishes all parts within 30 minutes without help. Verify the resulting project. A blank 16-bar template alone cannot pass. Keep unsuccessful sessions in the denominator. At least six of eight must pass.

| ID | First sound | Finish | Drums, bass, chords and 16 bars verified | Help | Pass | Observation |
|---|---|---|---|---|---|---|
| P01 | | | | | | |
| P02 | | | | | | |
| P03 | | | | | | |
| P04 | | | | | | |
| P05 | | | | | | |
| P06 | | | | | | |
| P07 | | | | | | |
| P08 | | | | | | |

Rank findings first by impact (data loss, blocked task, workaround, friction) and then number of participants affected. For each of the top ten or all findings if fewer, record affected sessions, reproduction steps, fix or scheduled milestone, and retest outcome. No sessions have been recorded yet.

## Separate checks

- **Piano roll** — Ask a tester to enter a 16-bar pattern in the piano roll. Record the prompt, timing from the start of entry to complete playback-ready notes, and saved result. Target under two minutes. Test this separately from the first-use brief.
- **Accessibility** — A blind participant uses their preferred screen reader and keyboard to create a clip and enter eight notes. Record software versions, how focus and values are announced, any assistance, and verify the new clip and note count. Keyboard automation alone cannot answer this.
- **Displays** — Move the main and detached windows between 100% and 200% displays. Check text, hit targets, drag position, focus and docking. Return to the original display and recheck Inspector width.
- **Controller** — Record two simultaneous MPE notes on separate channels. Bend one and change pressure and timbre on the other, edit one curve and compare playback with the recorded gestures.
- **Audio** — Use the [audio protocol](../../../desktop/AUDIO.md) and record actual buffer sizes. Check unplug and recovery with a removable output in a separate run. Do not count a larger negotiated period towards the 128-frame test.
- **Packages** — On a clean machine for each target, extract, launch, edit, play, close and reopen. Record the checksum and any installation prompts or missing runtime dependencies.
