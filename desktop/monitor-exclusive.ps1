# Stage a private benchmark and wait for the named shared-mode soak to finish.
# Always use the snapshotted worker and executable so rebuilds cannot change a queued run.
[CmdletBinding(DefaultParameterSetName='Queue')]
param(
    [Parameter(Mandatory,ParameterSetName='Queue')][string]$AfterSoak,
    [Parameter(Mandatory,ParameterSetName='Queue')][ValidatePattern('^[^"\r\n]+$')][string]$Endpoint,
    [Parameter(ParameterSetName='Queue')][switch]$SkipBuild,
    [Parameter(Mandatory,ParameterSetName='Worker')][switch]$Worker
)
$ErrorActionPreference='Stop'
if ($env:OS -ne 'Windows_NT') { throw 'The scheduled WASAPI test requires Windows.' }
if (!$Worker) {
    $after=(Resolve-Path -LiteralPath $AfterSoak).Path
    $prior=Get-Process -Id ([int](Get-Content -LiteralPath (Join-Path $after 'process-id.txt')))
    if ($prior.Path -ne (Join-Path $after 'soak.exe')) { throw 'The original soak is not running.' }
    $python=(Get-Command python -CommandType Application | Select-Object -First 1).Source
    $release=Join-Path $PSScriptRoot 'target\release'
    $audit=Join-Path $release 'latency-trial.exe'
    if (!$SkipBuild) {
        & $python (Join-Path $PSScriptRoot 'asio_build.py') build --locked --release --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml') --features asio,rt-audit --bin alujo-desktop --example edit_playback --example soak
        if ($LASTEXITCODE) { throw 'Audit build failed.' }
        Copy-Item -LiteralPath (Join-Path $release 'alujo-desktop.exe') -Destination $audit
    }
    $build=(& $audit --audio-build | ConvertFrom-Json)
    if (!$build.rt_audit) { throw 'Missing timing and allocation instrumentation.' }
    $dir=Join-Path $PSScriptRoot ('target\soaks\'+(Get-Date -Format 'yyyyMMdd-HHmmss-fff')+'-exclusive')
    New-Item -ItemType Directory -Path $dir | Out-Null
    Copy-Item -LiteralPath $audit -Destination (Join-Path $dir 'engine.exe')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\tools\check_live_edits.py') -Destination $dir
    Copy-Item -LiteralPath $PSCommandPath -Destination (Join-Path $dir 'monitor.ps1')
    & (Join-Path $release 'examples\edit_playback.exe') --fixture (Join-Path $dir 'eight')
    if ($LASTEXITCODE) { throw 'Could not create eight-track project.' }
    & (Join-Path $release 'examples\soak.exe') --fixture (Join-Path $dir 'fifty')
    if ($LASTEXITCODE) { throw 'Could not create fifty-track project.' }
    $plan=@{endpoint=$Endpoint; previous=$after; previousId=$prior.Id; python=$python; build=$build; engineHash=(Get-FileHash -LiteralPath (Join-Path $dir 'engine.exe')).Hash}
    $plan | ConvertTo-Json | Set-Content -Encoding utf8 -LiteralPath (Join-Path $dir 'plan.json')
    $child=Start-Process -FilePath (Get-Process -Id $PID).Path -WindowStyle Hidden -WorkingDirectory $dir -PassThru -ArgumentList @('-NoProfile','-NonInteractive','-File','monitor.ps1','-Worker') -RedirectStandardOutput (Join-Path $dir 'worker.log') -RedirectStandardError (Join-Path $dir 'worker-errors.log')
    $child.Id | Set-Content -Encoding ascii -LiteralPath (Join-Path $dir 'monitor-id.txt')
    return [PSCustomObject]@{Folder=$dir;MonitorId=$child.Id;AfterProcessId=$prior.Id}
}
Set-Location -LiteralPath $PSScriptRoot
$plan=Get-Content -LiteralPath 'plan.json' -Raw | ConvertFrom-Json
$state=[ordered]@{status='waiting';endpoint=$plan.endpoint;after=$plan.previousId;trials=@()}
function Save-TrialProgress {
    $state.updated=Get-Date -Format o
    $state | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 -LiteralPath 'result.json'
}
try {
    Save-TrialProgress
    $prior=Get-Process -Id $plan.previousId -ErrorAction SilentlyContinue
    if ($prior) {
        if ($prior.Path -ne (Join-Path $plan.previous 'soak.exe')) { throw 'The waiting process changed.' }
        $prior.WaitForExit()
    }
    $last=Get-Content -LiteralPath (Join-Path $plan.previous 'progress.jsonl') -Tail 1 | ConvertFrom-Json
    if ($last.final -ne $true -or $last.duration_s -lt 28800) { throw 'The original eight-hour run ended prematurely.' }
    if ((Get-FileHash -LiteralPath 'engine.exe').Hash -ne $plan.engineHash) { throw 'The audit binary changed.' }
    Start-Sleep -Seconds 3
    $state.status='testing'
    $state.started=Get-Date -Format o
    Save-TrialProgress
    foreach ($n in 128,256,512) {
        if ($n -eq 512 -and 'pass' -in $state.trials.budget) { break }
        $name="period-$n"
        $flags=@('-u','check_live_edits.py','engine.exe','eight','fifty','--exclusive',('"' + $plan.endpoint + '"'),'--frames',[string]$n,'--repeat','2','--summary',"$name.json")
        $test=Start-Process -FilePath $plan.python -ArgumentList $flags -WorkingDirectory $PSScriptRoot -WindowStyle Hidden -PassThru -RedirectStandardOutput "$name.jsonl" -RedirectStandardError "$name.log"
        if (!$test.WaitForExit(150000)) {
            $test.Kill($true)
            $test.WaitForExit()
            throw "The $n frame trial timed out."
        }
        if (!(Test-Path -LiteralPath "$name.json")) { throw "Missing results for $n frames." }
        $report=Get-Content -LiteralPath "$name.json" -Raw | ConvertFrom-Json
        if ($report.endpoint -ne ("WASAPI exclusive " + [char]0xb7 + " " + $plan.endpoint)) { throw 'Wrong endpoint.' }
        $state.trials+=@{frames=$n;exit=$test.ExitCode;budget=$report.budget;edits=$report.edits;drops=$report.dropouts;missing=$report.gap_frames;estimate=$report.request_to_output_ms;periods=@((@($report.runs.min_buffer) + @($report.runs.max_buffer)) | Where-Object { $null -ne $_ } | Sort-Object -Unique)}
        Save-TrialProgress
    }
    $state.status=if ('pass' -in $state.trials.budget) {'pass'} elseif ('incomplete' -in $state.trials.budget) {'incomplete'} else {'missed'}
    Save-TrialProgress
    if ($state.status -ne 'pass') { exit 2 }
} catch {
    $state.status='error'
    $state.reason=$_.Exception.Message
    Save-TrialProgress
    throw
}
