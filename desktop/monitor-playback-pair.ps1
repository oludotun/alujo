# Two consecutive muted shared-output trials of the same instrumented build.
[CmdletBinding(DefaultParameterSetName='Launch')]
param(
    [Parameter(Mandatory,ParameterSetName='Launch')][string]$Executable,
    [Parameter(ParameterSetName='Launch')][ValidateRange(1,28800)][int]$Seconds=28800,
    [Parameter(Mandatory,ParameterSetName='Run')][switch]$Worker
)
$ErrorActionPreference='Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Requires Windows and an active shared output.' }
if (!$Worker) {
    $commit = git -C $PSScriptRoot rev-parse HEAD
    if ($LASTEXITCODE) { throw 'Cannot identify checkout.' }
    $dir = Join-Path $PSScriptRoot ('target/soaks/'+(Get-Date -Format 'yyyyMMdd-HHmmss-fff')+'-pair')
    New-Item -ItemType Directory -Path $dir | Out-Null
    Copy-Item -LiteralPath $Executable -Destination (Join-Path $dir 'soak.exe')
    Copy-Item -LiteralPath $PSCommandPath -Destination (Join-Path $dir 'monitor.ps1')
    $plan = [ordered]@{
        checkout=$commit
        sha256=(Get-FileHash -LiteralPath (Join-Path $dir 'soak.exe')).Hash
        seconds=$Seconds
        created=(Get-Date -Format o)
    }
    $plan | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $dir 'plan.json') -Encoding utf8
    $monitor=Start-Process -FilePath (Get-Process -Id $PID).Path -WindowStyle Hidden -WorkingDirectory $dir -PassThru -ArgumentList @('-NoProfile','-NonInteractive','-File','monitor.ps1','-Worker') -RedirectStandardOutput (Join-Path $dir 'worker.log') -RedirectStandardError (Join-Path $dir 'worker-errors.log')
    $monitor.Id | Set-Content -LiteralPath (Join-Path $dir 'monitor-id.txt') -Encoding ascii
    return [PSCustomObject]@{Folder=$dir;MonitorId=$monitor.Id;SecondsPerRun=$Seconds}
}

Set-Location -LiteralPath $PSScriptRoot
$plan = Get-Content -LiteralPath 'plan.json' -Raw | ConvertFrom-Json
$env:ALUJO_AUDIT_WORKERS=$null
Add-Type -TypeDefinition @'
using System.Runtime.InteropServices;
public static class PlaybackHost {
    [DllImport("kernel32.dll")]
    public static extern bool GetSystemTimes(out long idle, out long kernel, out long user);
    [DllImport("kernel32.dll")]
    public static extern uint SetThreadExecutionState(uint flags);
    public static bool Awake(bool on) {
        return SetThreadExecutionState(on ? 0x80000001u : 0x80000000u) != 0;
    }
}
'@
function Read-ProcessorTimes {
    [long]$idle=0
    [long]$kernel=0
    [long]$user=0
    if (![PlaybackHost]::GetSystemTimes([ref]$idle,[ref]$kernel,[ref]$user)) { throw 'CPU counters unavailable.' }
    return @{idle=$idle;total=($kernel+$user)}
}
$state=[ordered]@{status='starting';runs=@();awake=[PlaybackHost]::Awake($true)}
function Save-PairStatus {
    $state | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath 'result.json' -Encoding utf8
}
try {
    foreach ($mode in 'idle','load') {
        if ((Get-FileHash -LiteralPath 'soak.exe').Hash -ne $plan.sha256) { throw 'Executable changed.' }
        $folder=New-Item -ItemType Directory -Path $mode
        $options=@([string]$plan.seconds)
        if ($mode -eq 'load') { $options+='--contend' }
        $trial=[ordered]@{mode=$mode;start=(Get-Date -Format o);flags=$options}
        $state.status=$mode
        $state.runs+=@($trial)
        $prior=Read-ProcessorTimes
        $job=Start-Process -FilePath (Join-Path $PSScriptRoot 'soak.exe') -WorkingDirectory $folder.FullName -ArgumentList $options -WindowStyle Hidden -PassThru -RedirectStandardOutput "$mode/progress.jsonl" -RedirectStandardError "$mode/diagnostics.log"
        $trial.processId=$job.Id
        $job.Id | Set-Content -LiteralPath "$mode/process-id.txt" -Encoding ascii
        Save-PairStatus
        do {
            $finished=$job.WaitForExit(10000)
            $now=Read-ProcessorTimes
            $delta=$now.total-$prior.total
            if ($delta -gt 0) {
                $busy=[math]::Round(100*(1-($now.idle-$prior.idle)/$delta),2)
                "$(Get-Date -Format o),$busy" | Add-Content -LiteralPath "$mode/cpu.csv" -Encoding ascii
            }
            $prior=$now
        } until ($finished)
        $job.WaitForExit()
        $trial.exit=$job.ExitCode
        $trial.exit | Set-Content -LiteralPath "$mode/exit-code.txt" -Encoding ascii
        $trial.end=Get-Date -Format o
        $last=Get-Content -LiteralPath "$mode/progress.jsonl" -Tail 1 | ConvertFrom-Json
        if ($last.final -ne $true -or $last.duration_s -lt $plan.seconds -or $last.muted -ne $true) {
            throw "Incomplete $mode run. See diagnostics.log."
        }
        $trial.final=$last
        $trial.continuity=($trial.exit -in 0,2 -and $last.rate -eq 48000 -and
            $last.dropouts -eq 0 -and $last.gap_frames -eq 0 -and $last.disk_dropouts -eq 0 -and
            $last.dsp_allocations -eq 0 -and $last.callback_allocations -eq 0)
        $trial.period128=($last.observed_buffers[0] -eq 128 -and $last.observed_buffers[1] -eq 128)
        Save-PairStatus
        # A completed dropout failure is still useful. Run the other condition.
    }
    $a,$b=$state.runs
    $state.comparable=($a.final.driver -eq $b.final.driver -and $a.final.rate -eq $b.final.rate -and
        $a.final.shared_event_output -eq $b.final.shared_event_output -and
        $a.final.cpu_burst_workers -eq 0 -and $b.final.cpu_burst_workers -gt 0)
    $state.status='complete'
} catch {
    $state.status='error'
    $state.error=$_.Exception.Message
    throw
} finally {
    [void][PlaybackHost]::Awake($false)
    Save-PairStatus
}
