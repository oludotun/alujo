[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [string]$Out = (Join-Path $PSScriptRoot 'target\packages')
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Run this wrapper on Windows.' }
$arguments = @((Join-Path $PSScriptRoot 'package.py'), '--out', $Out)
if ($SkipBuild) { $arguments += '--skip-build' }
& python @arguments
if ($LASTEXITCODE -ne 0) { throw "Windows packaging failed ($LASTEXITCODE)." }
