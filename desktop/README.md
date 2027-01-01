# Alujo desktop

The Graphite workspace pairs a wide Playlist with a floating Channel rack. Press **Alt+I** to open or hide the Inspector. Drag its left edge, or use **F10** to enter the width. Visibility and width are saved in logical points as local preferences, independent of the song. The Inspector follows track and clip selections. Double-click its edge to return to 256 points.

## Choose a scale or chord

Open **Song structure**. Under **Key** or **Chord**, choose a root and a scale or chord quality at the playhead. In **Piano roll → Scale**, choose **Highlight** or **Snap** and enable **Follow chord track** to use active chords. **Stamp** and **Inversion** use the same chord library. See [the music theory guide](../docs/results/phase5/theory.md) for voice leading and score analysis.

## Give an agent project access

Choose **Agent access and approvals** in the project menu. Start with **Suggest**. Issue a separate token for each client, copy it privately and dismiss the copy control. Review the destination, revision, operations and proposed changes before selecting **Approve once**. **Reject** discards a proposal. **Revoke** disables the token and removes its outstanding proposals. See [agent permissions](../docs/results/phase5/access.md) and [desktop connection setup](IPC.md).

## Check the local model worker

In a build from this checkout, open the project menu and choose **Model manager**. Review the test worker terms, accept for this session and select **Queue test**. Run the same seed twice to see **Complete** followed by **Reused**. Change the seed to request a fresh result. **Pause**, **Resume** and **Cancel** control these jobs only.

The built-in CPU test produces synthetic bytes. It reads no project audio, downloads no weights and changes no tracks. Closing the panel leaves jobs running. A new playback or disk dropout pauses the queue until you resume it. Changing projects or quitting cancels pending work. Verified results stay in the local settings folder under `worker-cache`. See [Phase 5A checks and limits](../docs/results/phase5/README.md).

Select a clip and open **Project files → Trace selected clip** to inspect its sources. **Export song** writes an origin record next to each audio file. See [the P5-03 guide](../docs/results/phase5/provenance.md) for optional C2PA signing.

Open **Branches and mixer snapshots** in the project menu to fork a song, review a merge, compare two renders at matched loudness, or recall a subset of mixer controls. See [the P5-04 guide](../docs/results/phase5/versions.md).

Open **AI assistant** from the project menu. Choose a local or cloud model and set a task budget. **Review request** shows the destination and outgoing context. **Send this request** permits one transfer. Suggested edits have a separate review card with synchronized before/after listening and accept, reject and undo controls. The request includes the active clip, selected clip and note IDs, counts and any open audio edit range for that clip. Selections over 256 IDs of either kind are marked incomplete. Narrow them before asking for a bulk edit. See [workflow examples](../docs/results/phase5/workflow-fixes.md) and [the P5-06 guide](../docs/results/phase5/assistant.md).

The desktop engine and CLI expose the same [14 MCP tools](../docs/results/phase5/mcp.md). Agents can inspect branches and comments, request comparisons, draft notes or a rendered take, and analyze timing on authorized project audio.

Use **Comments** in the project menu or playlist to pin feedback to a bar, the selected track or a single piano-roll note. **Go to** finds its current location. **Detached** keeps feedback whose target was removed. See [the P5-05 guide](../docs/results/phase5/comments.md).

## Run from a checkout

Use the repository's Rust toolchain. Linux needs ALSA, udev, Wayland and X11 development headers. The [desktop workflow](../.github/workflows/desktop.yml) lists the packages. The separate workspace keeps graphics and device libraries out of standalone builds.

```sh
cargo build --locked --release --manifest-path plugins/Cargo.toml --bin alujo-plugin-host --target-dir desktop/target
cargo run --locked --release --manifest-path desktop/Cargo.toml --target-dir desktop/target
```

You can also pass a project folder after `--`. On first launch the app creates **First beat** under the local Alujo settings directory. Windows uses `%LOCALAPPDATA%\Alujo`, macOS uses `~/Library/Application Support/Alujo` and Linux uses `$XDG_CONFIG_HOME/Alujo` or `~/.config/Alujo`. Set `ALUJO_HOME` to isolate a test workspace. The app remembers recent folders. Opening an existing song edits that song directly. Make a working copy before editing a verified render project.

Press **F12** while stopped to select an audio output and buffer size. Windows x64 packages include WASAPI exclusive and **Scan ASIO**. Shared playback is the default. See [audio setup and timing](AUDIO.md) for testing instructions.

## Use a third-party effect

1. Select a track or the master strip. Press **Shift+F8** to open Devices. Expand **Plug-ins · CLAP / VST3**.
2. Choose **Scan files** or **Scan folder**. Only scan plugins you trust. Each scanned library runs under your account in a separate process. Native code can access your files. Windows VST3 bundles can be scanned from their parent directory.
3. Filter by maker or name and click **+** beside the effect to append it. Click the effect in the chain to show its controls. Drag a value or click it and type. CLAP uses native ranges. VST3 values run from 0 to 1. Each settled edit is checked in a helper and committed as one undoable change. Use **Reset**, **Bypass**, **Earlier**, **Later** and **Remove** to adjust the chain.
4. If a scan fails, check the blocked entry and use **Try again** after correcting the installation. If a plugin stops responding, select **Restart from saved state**. This rebuilds playback at the playhead. A missing or changed binary, missing state or failed restore leaves the device in place and passes dry audio. Rescan the exact original binary to reconnect it. Keep the project’s assets with the journal.
5. Use **Test** for a repeatability check, or let it run in the background on first insertion. A failed restore deserves a manual check before you rely on a saved session. **Host sharing** groups eligible adjacent effects on the next graph load. **Buffered** adds a compensated 128-frame period. On Windows, **Open plug-in window** edits a separate instance. Close it within 30 minutes to apply the changes. Keep the project revision unchanged during this edit.
6. Add an instrument to a track with a note clip. It goes at the start of the chain. In **Channels & pins**, choose up to 64 track channels and map stereo pairs, including optional mid/side processing. Use **Create output tracks** for an instrument with several outputs. This uses a separate instance for each output, so independent random voices can differ. Choose **Ports** on a send to choose the pair and tap before effects.
7. Search **Presets** by name, format or tag. Audition a candidate or replace the selected device. An Alujo preset file carries plugin state when available. It does not contain executable code or bundled sample libraries. Keep projects on copies while testing. Older builds cannot open all new device types.
8. **Freeze / bounce** prints the selected prefix or track. A project edit can mark a print outdated. Reprinting or unfreezing an earlier insert clears later prints that depend on it, including affected buses and the master. Use **Unfreeze** or repeat the freeze. Bounce replaces clips and effects. Consolidate keeps the effects. Resample adds a muted audio track. Choose a tail in beats when needed. Undo restores the previous arrangement.
9. Ordinary desktop exports include active plugins. To transfer a verified render choose **Verified bundle** and a parent folder outside the project. Keep the whole new folder together, including the journal, frozen samples, originals and receipt. Missing or failed effects without a usable freeze stop the export. Keep all referenced state and frozen files intact, including those saved with presets. Verification checks these files even when a later print supplies the sound. A valid freeze works without the installed plugin.

Keep the packaged helper beside the executable. See [supported layouts and open checks](../docs/results/phase4/printing.md).

## Record standalone audio (Phase 3 preview)

Open the project menu and choose **Record audio…**. Select **Scan inputs**, choose a device at the project sample rate and arm the channels you want. An ASIO-enabled Windows build offers a separate **Scan including ASIO** button. Start recording explicitly, then choose **Stop and save**. Each armed input has its own dry, mono RF64 WAV file in the project’s `recording/take-…/` folder.

Use a test project and keep the original take folder. Capture runs on a separate clock from playback. Dry monitoring defaults to **Off**. **Auto** monitors while stopped or recording. **Always** also monitors during playback when buffering. Use headphones. Route each input to a new or existing audio track. The monitor sends an attenuated mix to the first output pair on the default float32 device at the project rate. It defaults to dry. **Monitor through destination inserts** uses the insert settings at capture start and lists bypassed devices. Each insert must fit the selected limit (3 ms by default) and the chain must fit the 64-frame software budget. The files always stay dry. **Retrospective capture** keeps a rolling 1–300 seconds in RAM, up to 1 GiB. Choose **Capture and stop** to save the retained audio or **Discard buffer** to drop it.

### Calibrate and align a take

**Measure cable loopback** is an explicit test for the shared default float32 output at the project rate. Play and stop to establish the output period. Disconnect speakers, disable direct monitoring, lower the gain and patch output 1 to the first armed line input. **Play test sweep and measure** emits a short sweep and checks the return. It saves the measured delay for matching input and output names, sample rate and observed periods. For other configurations use the return WAV workflow below. No sweep plays during normal recording.

When ordinary recording begins during same-rate playback, the recorder can estimate where the first input callback fell on the timeline. The engine and recorder use the same monotonic clock and retain the initial input delay. The session stores the placement estimate and any loop bounds. **Follow recorded transport** restores it. **Align loop passes** compensates latency and starts at the first available loop boundary with a full pass. The initial partial pass remains in the take. Check placement and drift on the actual device. A punch mark takes precedence when opening a session.

### Place, recover and comp

1. During ordinary recording, use **Punch in** and **Punch out**, or press **F2** twice. A footswitch that sends F2 can use this shortcut. These marks use the reported playhead and the latest complete input callback. Disk write delays do not move the source marks. Save the take, then review the range. The files include audio on both sides.
2. In **Takes and recovery**, select a session. The panel opens on startup for unplaced interrupted sessions. Each input can go to a new track or a distinct existing audio track. The preview samples the first input. **Archive take** renames the raw folder and keeps the files.
3. Set a start tick, the number of source frames to skip and a punch length in frames. Zero length uses the remaining audio. Placement subtracts latency and adds the signed offset. **Song start** also clears latency. Check these values before placing. **Loopback calibration** saves a reference WAV and measures a separately captured, start-aligned return WAV. An estimate is used when no saved profile matches.
4. To turn repeated passes into takes, set a punch length and enable **Split repeating punch range into grouped takes**. Select **Place all inputs in one edit**. The first pass plays. Select a clip and open **Audio edits** to swipe a different take across a range, or enter ticks and choose a take. One undo reverts the entire grouped swipe.

### Edit audio and timing

Select clips in the Playlist and choose **Audio edits**, also available as **Audio and time editing** on the project menu. Set the range in ticks and choose the ripple scope. Cutting retains clips and automation for **Paste at start**. An insert needs a ripple scope. Range Duplicate creates independent content while retaining links among the copies. Use linked duplicate for edits that should also change the original. See [editing and project compatibility](../docs/results/phase3/arrangement-fixes.md). The editor also offers a batch name prefix, gain and four fade shapes. Select two overlapping clips for an equal-power crossfade. Click the gain graph to add points and right-click to remove the nearest one.

Choose **Analyse source audio** for source peak and loudness, transient detection, tempo guesses, silence removal, slicing, groove extraction and sixteenth-note quantisation. Analysis uses the entire underlying asset. Use forward audio without loops, warp or transposition for slicing to clips or stripping silence. To warp, set source frames and relative destination ticks. The frame pairs must increase strictly on both sides. Quantising fills in the marker table. Choose **Apply warp** to commit it. New markers follow relative ticks through tempo edits. Clear **Keep marker ticks aligned when tempo changes** to lock the destination frames. Existing frame-only projects keep their original timing.

**Full** uses Signalsmith Stretch for playback, export and tempo-matched preview. It offers pitch up to ±2 octaves, formant shift up to ±1 octave and formant preservation. **Protect original attacks** is available with both shifts at zero. **Beats** can repeat short tails with crossfades. The Playlist prepares edited waveforms in the background. See the [reference measurements](../docs/results/phase3/signalsmith.md) for the tested range and limitations.

In **Piano roll → MPE**, select overdub, replace the clip range, sixteenth-note step input or retrospective capture. Scan and select a MIDI input. Retrospective capture offers up to 30 minutes of history and a tempo estimate. Finish or capture to write notes into the selected clip. On input overflow, range replacement is cancelled. Choose **Overdub partial take** to keep the captured notes alongside the original, or **Discard**.

### Save a portable copy

Use **Project files** to collect the current project, save a compact copy or make a track and mixer template. Compact keeps the full library when a device has frozen audio. Refresh or remove stale active prints first. Templates omit frozen audio from devices and presets. Review retained sampler audio and plugin state before sharing. Choose a new folder outside the current project. Copies have independent histories. The source retains raw recording folders and undo history. For a [full backup](../docs/results/phase3/portability-fixes.md), close the project and copy the entire folder. Open a template and save a new copy before editing it. For missing PCM files choose **Relink** and select matching audio. The app verifies the rate, frame count and decoded sample digest.

See [recording limits, test evidence and open work](../docs/results/phase3/README.md) before relying on the preview.

## Make a beat

1. First beat has seven silent instruments. In the Channel rack, click cells in the Kick, Snare and Hi-hats rows. Each block of four cells is a beat in 4/4. Press **Space**. Use **PAT** to repeat the selected pattern or **SONG** for the arrangement.
2. Click Bass, then **F7**. Draw notes or focus the roll and use arrows and Enter. Right-click removes notes. The starter clips each repeat a one-bar pattern over sixteen bars. Change the pattern length for a longer phrase. Use **S** at the playhead, then **Make unique**, for independent variation.
3. Use **F9** for the mixer, **F8** for devices and **A** for automation. Drag a fader in Touch mode during playback to record a move. Write starts on the selected track. Latch holds the last touched value until playback stops. Press Escape to cancel an active edit.
4. The project menu opens another project or creates one in an empty folder. Committed edits save automatically. **Ctrl+H** opens history, where you can name and restore versions. **Ctrl+Z** undoes your own last edit. The Agent view filters history by author.

## Navigate

| Control | Action |
|---|---|
| Ctrl+E | Export the saved mix as WAV, FLAC or AIFF |
| Ctrl+Alt+↑ / ↓ | Move the selected track up or down |
| Ctrl+Shift+Delete | Confirm deletion of the selected track and dependants |
| Ctrl+A / Ctrl+C / Ctrl+X / Ctrl+V | In the piano roll, select all, copy, cut and paste at the cursor |
| F5 / F6 / F7 / F9 | Playlist / Channel rack / Piano roll / Mixer |
| Ctrl+K / F10 | Find commands / save layouts and change shortcuts |
| Alt+B / Alt+I | Toggle Browser / Inspector |
| F11 / Shift+F11 | Expand the editor / detach or dock it |
| F4 / F12 | Structure / audio and diagnostics |
| Home / Space / L | Stop / play or pause / loop |
| Insert / N | Create a clip / enter a note and advance |
| Shift-click or drag empty space | Extend the selection or select a box |
| Ctrl-drag / Ctrl+Alt-drag | Independent / linked copy |
| Ctrl+D / Ctrl+Shift+D / Ctrl+U | Duplicate / linked duplicate / make unique |
| Drag lower or upper right edge | Change duration or extend as a loop |
| Alt+arrows / Alt+Shift+left or right | Move / resize |
| Z / Shift+Z | Fit selection / fit project |

Use Command for Control on macOS. F10 also sets how many seconds the engine keeps playing after the last client disconnects. The presets in F10 cover selected familiar keys. Open the command list for the active bindings. A detached panel is an independent native window. Docking choices persist when switching projects.

- [Browser and mixer](WORKFLOWS.md)
- [MIDI, piano roll and device parameters](../docs/results/phase2/piano.md)
- [Live audio and driver checks](AUDIO.md)
- [Connect an agent](IPC.md)
- [Unsigned builds](PACKAGING.md)

## Development checks

```sh
cargo fmt --manifest-path desktop/Cargo.toml --all --check
cargo clippy --manifest-path desktop/Cargo.toml --locked --release --all-targets -- -D warnings
cargo test --manifest-path desktop/Cargo.toml --locked --release --all-targets
cargo run --manifest-path desktop/Cargo.toml --locked --release -- --ui-check target/check-graphite
```

Use a fresh folder for each UI check. It runs a real engine and feeds keyboard and pointer events into egui. It saves the fixture, workspace preferences and an accessibility summary to that folder. The screen reader and producer trials still require human participants.

## Windows playback queue

The [restart-aware queue](../tools/playback-queue.md) runs two muted eight-hour trials and then 192 live edits. Use a separate directory for each campaign.
