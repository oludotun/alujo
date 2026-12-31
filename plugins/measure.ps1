# Run the explicitly selected pinned CLAP gain only, without a device.
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$Probe,
    [Parameter(Mandatory)] [string]$Gain,
    [int]$Blocks = 2000
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
foreach ($frames in 64, 128, 480, 512) {
    foreach ($count in 1, 10, 50, 100) {
        $row = & $Probe $Gain org.rust-audio.clack.gain $frames $count $Blocks
        if ($LASTEXITCODE -ne 0) { throw "Probe failed at $frames frames and $count instances" }
        $stats = $row | ConvertFrom-Json
        if ($stats.changed_blocks -ne 0 -or $stats.blocks -ne $Blocks -or
            $stats.frames -ne $frames -or $stats.instances -ne $count -or $stats.peak -ne 0.24609375) {
            throw "Incorrect gain output or workload at $frames frames and $count instances"
        }
        $row
    }
}
