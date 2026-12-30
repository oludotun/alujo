# Capture the same warm-up frame at the three prototype scales without
# changing the display. These checks cover image geometry, not legibility.
[CmdletBinding()]
param([ValidateSet('IntegratedGpu', 'DiscreteGpu')][string]$Adapter = 'IntegratedGpu')

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$exe = Join-Path $PSScriptRoot 'target\release\alujo-ui-lab.exe'
if (!(Test-Path -LiteralPath $exe)) { throw 'Build alujo-ui-lab first. See lab/README.md.' }
$folder = Join-Path (Split-Path $PSScriptRoot -Parent) ('target\ui-scales\' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
[void][IO.Directory]::CreateDirectory($folder)
Write-Output "Frames and logs in $folder"
$rows = foreach ($renderer in 'egui','slint','hybrid') {
    foreach ($scale in '1','1.5','2') {
        $base = Join-Path $folder "$renderer-$scale"
        $frame = "$base.png"
        & $exe $renderer $Adapter 1 $scale $frame > "$base.log" 2>&1
        if ($LASTEXITCODE -ne 0) { throw "Capture failed. See $base.log" }
        $factor = [double]::Parse($scale, [Globalization.CultureInfo]::InvariantCulture)
        $bitmap = [Drawing.Bitmap]::new($frame)
        try {
            if ($bitmap.Width -ne 1280 * $factor -or $bitmap.Height -ne 800 * $factor) {
                throw "Incorrect dimensions in $frame"
            }
            # Look for distinct drawing in the title, clips and piano roll.
            foreach ($region in @(@(6,2,180,28),@(100,32,228,104),@(100,470,228,620))) {
                $colors = [Collections.Generic.HashSet[int]]::new()
                for ($y = $region[1]; $y -lt $region[3]; $y++) {
                    for ($x = $region[0]; $x -lt $region[2]; $x += 2) {
                        [void]$colors.Add($bitmap.GetPixel([int]($x*$factor), [int]($y*$factor)).ToArgb())
                    }
                    if ($colors.Count -gt 1) { break }
                }
                if ($colors.Count -lt 2) { throw "Blank area at $region in $frame" }
            }
            [pscustomobject]@{
                renderer = $renderer
                adapter = Get-Content -LiteralPath "$base.log" -First 1
                scale = $scale
                width = $bitmap.Width
                height = $bitmap.Height
                sha256 = (Get-FileHash -LiteralPath $frame -Algorithm SHA256).Hash
            }
        } finally {
            $bitmap.Dispose()
        }
    }
}
$rows | Export-Csv -LiteralPath (Join-Path $folder 'scales.csv') -NoTypeInformation
$rows | Format-Table renderer,scale,width,height
