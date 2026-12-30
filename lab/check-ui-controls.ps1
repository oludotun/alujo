# Interactive Windows session required. Exercise only the two lab processes
# started here, through UI Automation. No keystrokes or screen reader required.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$exe = Join-Path $PSScriptRoot 'target\release\alujo-ui-lab.exe'
$element = [Windows.Automation.AutomationElement]
$scope = [Windows.Automation.TreeScope]
$truth = [Windows.Automation.Condition]::TrueCondition

function Wait-AlujoValue($Getter, $Expected, $Name) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $value = & $Getter
        if ($value -eq $Expected) { return }
        Start-Sleep -Milliseconds 100
    } while ($timer.Elapsed.TotalSeconds -lt 3)
    throw "$Name returned '$value'. Expected '$Expected'."
}

foreach ($tool in 'egui','slint') {
    $proc = Start-Process -FilePath $exe -ArgumentList $tool,'inspect' -WindowStyle Normal -PassThru
    try {
        $match = [Windows.Automation.PropertyCondition]::new($element::ProcessIdProperty, [int]$proc.Id)
        $timer = [Diagnostics.Stopwatch]::StartNew()
        $controls = @{}
        do {
            if ($proc.HasExited) { throw "$tool exited during startup" }
            Start-Sleep -Milliseconds 300
            $windows = $element::RootElement.FindAll($scope::Children, $match)
            $visible = @($windows | Where-Object { $_.Current.Name -and !$_.Current.IsOffscreen })
            $panel = $visible | Where-Object { $_.Current.Name -like "*$tool input check" } | Select-Object -First 1
            if ($panel -and $visible.Count -ge 2) {
                $controls = @{}
                foreach ($item in $panel.FindAll($scope::Descendants, $truth)) {
                    $type = $item.Current.ControlType.ProgrammaticName
                    if ($type -in 'ControlType.Button','ControlType.Edit','ControlType.Slider') {
                        $controls[$item.Current.Name] = $item
                    }
                }
                if ($controls.Count -ge 7) { break }
            }
        } while ($timer.Elapsed.TotalSeconds -lt 15)

        foreach ($label in 'Track 1','Clip 1','Note 1','Rename track','Scroll','Zoom','Selection width') {
            if (!$controls[$label]) { throw "$tool did not expose $label in its input panel" }
        }
        foreach ($name in 'Track','Clip','Note') {
            $button = $controls["$name 1"]
            $button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
            Wait-AlujoValue { $button.Current.Name } "$name 2" $name
        }
        $edit = $controls['Rename track'].GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
        $edit.SetValue('Bass 02')
        Wait-AlujoValue { $edit.Current.Value } 'Bass 02' 'Rename track'
        $positions = [ordered]@{ Scroll = 180; Zoom = 1.375; 'Selection width' = 225 }
        foreach ($name in $positions.Keys) {
            $slider = $controls[$name].GetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern)
            $slider.SetValue($positions[$name])
            Wait-AlujoValue { $slider.Current.Value } $positions[$name] $name
        }
        Write-Output "$tool passed two windows, three counters, one text field and three sliders."
    } finally {
        if (!$proc.HasExited) {
            [void]$proc.CloseMainWindow()
            if (!$proc.WaitForExit(3000)) { $proc.Kill() }
        }
        $proc.Dispose()
    }
}
