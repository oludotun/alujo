# Alujo desktop

The Graphite workspace pairs a wide Playlist with a floating Channel rack. Press **Alt+I** to open or hide the Inspector. Drag its left edge, or use **F10** to enter the width. Visibility and width are saved in logical points as local preferences, independent of the song. The Inspector follows track and clip selections. Double-click its edge to return to 256 points.

## Run from a checkout

Use the repository's Rust toolchain. Linux needs ALSA, udev, Wayland and X11 development headers. The [desktop workflow](../.github/workflows/desktop.yml) lists the packages. The separate workspace keeps graphics and device libraries out of standalone builds.

```sh
cargo run --locked --release --manifest-path desktop/Cargo.toml
```

You can also pass a project folder after `--`. On first launch the app creates **First beat** under the local Alujo settings directory. Windows uses `%LOCALAPPDATA%\Alujo`, macOS uses `~/Library/Application Support/Alujo` and Linux uses `$XDG_CONFIG_HOME/Alujo` or `~/.config/Alujo`. Set `ALUJO_HOME` to isolate a test workspace. The app remembers recent folders. Opening an existing song edits that song directly. Make a working copy before editing a verified render project.

Press **F12** while stopped to select an audio output and buffer size. Windows x64 packages include WASAPI exclusive and **Scan ASIO**. Shared playback is the default. See [audio setup and timing](AUDIO.md) for testing instructions.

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
