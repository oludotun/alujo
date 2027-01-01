# Windows playback queue

This local harness measures muted output. It runs an idle eight-hour trial, a second eight-hour trial with 16 CPU burst workers and a 192-edit latency matrix. It targets the Realtek speakers endpoint at 48 kHz. The latency matrix requests exclusive 128, 256 and 512 frames, then shared 128. Exclusive trials can temporarily occupy the device. Leave the default device unchanged and keep the computer on AC power. Allow at least 18 logical processors.

Use Python 3.11 or later with `psutil` installed for the isolated interpreter. The queue needs an interactive Windows audio session. It holds the system awake while running. Run `python -B tools/test_playback_queue.py` for synthetic recovery checks without registering anything or opening audio.

## Prepare a fresh directory

Use a trusted local directory outside the checkout and accessible only to your account. Build the two binaries on the intended revisions before starting playback. Use `cargo build --locked --release --manifest-path desktop/Cargo.toml --features asio,rt-audit --example soak` for the endurance binary and the same command with `--bin alujo-desktop` in place of `--example soak` for latency.

Copy these files into the directory, preserving the paths below. The song fixtures must be self-contained instrument projects with an editable clip and 8 and 50 tracks respectively.

- `soak.exe`, `alujo-desktop.exe` and `playback_queue.py` from the release outputs and tools directory.
- `src/tools/check_live_edits.py` and `src/tools/agent_fixture.py` from the desktop build revision.
- `eight/ops.jsonl` and `fifty/ops.jsonl` from the two fixtures.

From that directory, set `$soakRevision` and `$latencyRevision` to the full Git commit IDs of the two builds. Create the manifest once using PowerShell 7.

```powershell
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath plan.json) { throw 'Use a fresh directory.' }
$files = @{}
foreach ($name in 'soak.exe','alujo-desktop.exe','playback_queue.py','eight/ops.jsonl','fifty/ops.jsonl','src/tools/check_live_edits.py','src/tools/agent_fixture.py') {
    $files[$name] = (Get-FileHash -Algorithm SHA256 -LiteralPath $name).Hash.ToLowerInvariant()
}
@{seconds=28800; files=$files; soak_commit=$soakRevision; latency_commit=$latencyRevision} |
    ConvertTo-Json | Set-Content -LiteralPath plan.json -Encoding utf8
python -I -B playback_queue.py --install
if ($LASTEXITCODE -eq 0) { python -I -B playback_queue.py --run }
```

The initial foreground command stays open for the campaign. `--install` registers the frozen script under the current user's Windows Run entry `AlujoPlaybackQueue`. After sign-in it waits 60 seconds, verifies the files and restarts only the unfinished stage in a new folder. Keep the old folders and the manifest unchanged. A single supervisor owns the queue lock.

## Reading and controlling a run

`REPORT.md` and `status.json` show progress. `results.json` records completed stages. The supervisor checks predecessor identities, raw logs and exit codes before advancing. A completed measurement can fail the quality criteria and still advance. A failed 128-frame negotiation is distinct from a dropout. Latency verification reconstructs all 192 rows and checks each time against the strict 50 ms limit. A missing or altered result blocks the queue.

Create a file named `HOLD` to block the next stage or latency batch. Check `errors.log` for the cause of a blocked run. After resolving it and removing the hold, restart with `--run`. The sign-in entry is removed on completion. To remove it earlier use `python -I -B playback_queue.py --uninstall`. This leaves any running worker alone. Use a new directory for a different script, build or fixture.
