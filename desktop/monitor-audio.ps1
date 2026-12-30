# Start the silent desktop audio soak in a dedicated folder. No device change.
[CmdletBinding()]
param(
    [ValidateRange(1,86400)][int]$Seconds = 28800,
    [int]$AfterProcessId = 0,
    [switch]$Scroll,
    [switch]$ScrollFirst30,
    [switch]$Contend,
    [switch]$SkipBuild,
    [switch]$Worker
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Use the cargo soak example directly on Linux or macOS.' }
if ($Worker) {
    if ($AfterProcessId -gt 0) {
        $previous = Get-Process -Id $AfterProcessId -ErrorAction SilentlyContinue
        if ($previous) { $previous.WaitForExit() }
    }
    $options = @([string]$Seconds)
    if ($ScrollFirst30) { $options += '--scroll-first-30' }
    if ($Scroll) { $options += '--scroll' }
    if ($Contend) { $options += '--contend' }
    $job = Start-Process -FilePath (Join-Path (Get-Location) 'soak.exe') -ArgumentList $options -WindowStyle Hidden -PassThru -RedirectStandardOutput 'progress.jsonl' -RedirectStandardError 'diagnostics.log'
    $job.Id | Set-Content -Encoding ascii -LiteralPath 'process-id.txt'
    $job.WaitForExit()
    $job.ExitCode | Set-Content -Encoding ascii -LiteralPath 'exit-code.txt'
    exit $job.ExitCode
}
if (-not $SkipBuild) {
    & cargo build -j 4 --features rt-audit --release --locked --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml') --example soak
    if ($LASTEXITCODE -ne 0) { throw 'Unable to build the desktop audio fixture' }
}
$target = Join-Path $PSScriptRoot 'target'
$dir = Join-Path $target ('soaks\' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
New-Item -ItemType Directory -Path $dir -ErrorAction Stop | Out-Null
Copy-Item -LiteralPath (Join-Path $target 'release\examples\soak.exe') -Destination $dir
$flags = @('-NoProfile','-NonInteractive','-File',('"' + $PSCommandPath + '"'),'-Worker','-Seconds',[string]$Seconds,'-AfterProcessId',[string]$AfterProcessId)
if ($ScrollFirst30) { $flags += '-ScrollFirst30' }
if ($Scroll) { $flags += '-Scroll' }
if ($Contend) { $flags += '-Contend' }
$workerProcess = Start-Process -FilePath (Get-Process -Id $PID).Path -ArgumentList $flags -WorkingDirectory $dir -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $dir 'worker.log') -RedirectStandardError (Join-Path $dir 'worker-errors.log')
[PSCustomObject]@{ Folder=$dir; MonitorId=$workerProcess.Id; Seconds=$Seconds; AfterProcessId=$AfterProcessId }
