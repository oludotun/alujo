# Isolated desktop effects

Windows x64 release preview, 31 December 2026. This follows the [first bridge tests](host.md). The test inputs were synthetic buffers and pinned gain examples. The endurance runs started before this work and do not qualify the new build.

## What works

The [Devices editor](../../../desktop/README.md#use-a-third-party-effect) appends CLAP and Windows VST3 effects to a track or the master. A user selects trusted files or a folder. The background scanner opens one disposable process per library, enumerates compatible classes and caches by path, size, modification time and BLAKE3 hash. A failed entry is blocked until a retry or a changed file. This is crash isolation. A plugin retains the user's file and network permissions.

The desktop stores format, exact plugin ID, binary fingerprint, display name, stable parameter IDs and an optional state digest in the ordinary device record. Executable paths come only from the local catalog. The engine rechecks the binary before launch. The preview reuses device insert and update transactions. Each settled edit runs on a temporary host. State-capable plugins write a bounded immutable asset under `assets/<digest>.plugin` before the revision-checked journal edit. A failed edit keeps the previous device. Collect, compact and template copies include referenced state. Keep the entire original project for undo and history.

On playback the graph worker processes one 128-frame stereo period for every two 64-frame DSP blocks. The graph compensates the 128-frame delay. The device callback still reads queued packets. Missing files or a rejected restore leave an aligned dry placeholder and warning. A runtime fault fades the affected output toward silence. The restart control rebuilds the graph at the displayed position using the last committed state. It can interrupt playback. A plugin graph disables native packet rewind because a third-party process cannot be rewound by copying native filter history.

## Evidence

| Check | Observation |
|---|---|
| CLAP gain | Scanned by stable ID. Saved 0.25 gain, changed to 0.75, restored 0.25, restarted into a new process and recovered 0.25 without resending the parameter. |
| Windows VST3 gain | Found only the processor class, rejected an unrelated ID, and checked four normalized gain settings on both channels. The pinned example has empty state streams. Its committed overrides provide recall. |
| VST3 state fixture | A [disposable derivative](../../../plugins/state_fixture.py) of the pinned example wrote an eight-byte component state. Read, write, seek, tell, restore and fresh-process recovery passed. |
| Desktop journal | Both formats reproduced quarter gain sample for sample over 1,024 stereo frames after reopen. Undo restored dry audio and redo restored the wet signal. Active inserts prevented offline render. |
| Recovery | An invalid library was blocked. Corrupted CLAP state failed the next edit and preserved dry playback. Changed binaries were skipped. Rescanning the original binary at a different path restored the wet signal for both formats. |
| Windows package | The unpacked release scanned both pinned effects. Headless pointer events inserted each from the Devices list, dragged the parameter and undid the change. The general desktop UI check also passed. |
| Regression checks | 108 core and 100 desktop tests passed. The separate desktop project recall check, seven opt-in host tests, Windows Clippy and offline dependency checks also passed. |
| Isolation | The bridge suite checks sequence and message bounds, malformed frames, helper exit and timeout. The opt-in cases include a stalled CLAP helper and independent native rendering. |

## Reproduce

Use the pinned fixtures and [host test commands](../../../plugins/README.md#checks) first. From the repository root in PowerShell, keep the two release binaries in the same disposable target directory.

```powershell
$env:CARGO_TARGET_DIR = "$PWD/target/phase4-isolated"
cargo build --manifest-path plugins/Cargo.toml --release --locked --bin alujo-plugin-host
cargo build --manifest-path desktop/Cargo.toml --release --locked --bin alujo-desktop
$env:ALUJO_TEST_HOST = "$env:CARGO_TARGET_DIR/release/alujo-plugin-host.exe"
$env:ALUJO_HOME = "$PWD/target/recall-$([guid]::NewGuid())"
cargo test --manifest-path desktop/Cargo.toml --release --locked --lib plugin_project_recall -- --ignored
foreach ($ext in "clap","vst3") {
    $dir = "$PWD/target/ui-$([guid]::NewGuid())"
    $env:ALUJO_HOME = "$dir/home"
    & "$env:CARGO_TARGET_DIR/release/alujo-desktop.exe" --plugin-ui-check "$dir/test" "$PWD/target/gain.$ext"
}
```

## Limits

- One child per active effect, one stereo float input and output, zero reported internal latency. No instrument, MIDI or multi-bus support in this preview. VST3 is Windows-only.
- The controls use CLAP native values and VST3 normalized values. There are up to 256 saved parameter overrides and 1 MiB per state message. Timeline automation, vendor windows, spontaneous plugin edits and periodic live checkpoints remain open.
- Verified freeze and wet offline export remain open. Bypassing or removing effects permits dry export. The original plugin files are never bundled into a project.
- No compatibility claim for a commercial plugin collection, physical-device performance, independent listening, large-library scan endurance or cross-platform runtime. The full [Phase 4 acceptance checks](../../spec/phase-04.md) remain open.
