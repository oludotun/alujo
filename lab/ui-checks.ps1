# Local review of the two Windows inspectors. No system settings change.
[CmdletBinding()]
param([switch]$SelfTest)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $PSScriptRoot 'target\release\alujo-ui-lab.exe'
if (!$SelfTest -and !(Test-Path -LiteralPath $exe)) { throw 'Build alujo-ui-lab first. See lab/ui-checks.md.' }
$folder = Join-Path $root 'local\ui-checks'
if ($SelfTest) { $folder = Join-Path $root ('target\ui-checks\test-' + [guid]::NewGuid().ToString('N')) }
[void][IO.Directory]::CreateDirectory($folder)
$path = Join-Path $folder 'review.json'
$tools = @('egui', 'Slint')
$choices = @('Pending', 'Passed', 'Issue', 'Unavailable')
$steps = @(
    @('Two windows',
      'Choose Open egui or Open Slint above. Look for the large timeline and the small input check panel. Use Alt+Tab if one covers the other. Move the panel beside the timeline.',
      'The meters move. The panel has Track, Clip, Note, Rename track and three sliders.'),
    @('Keyboard and focus',
      'Click the small panel. Use Tab and Shift+Tab to move between controls. Press Space once on each Track, Clip and Note button. Switch to the timeline and back with Alt+Tab.',
      'Focus is visible and returns to the panel. Each activated number increases by one. The buttons only test counters.'),
    @('Screen reader',
      'If Narrator is off, press Windows+Ctrl+Enter to start it. Tab through the panel and activate Track, Clip and Note. Listen before and after. Use the same shortcut to stop Narrator only if you started it.',
      'You hear each label, role and changed number. Also listen for Rename track and the slider names. Record the words you hear.'),
    @('Track name',
      'Click Rename track. Type Bass 01, select 01, replace it with 02, then switch windows and return.',
      'The field still reads Bass 02. This tests text input. It does not rename a real track.'),
    @('Composed text',
      'If you have a composition input method, use Windows+Space to select it. In Rename track, start composing, choose a candidate and commit it. Cancel another composition with Escape. Switch back to the original keyboard.',
      'The chosen text appears once. Cancelling adds nothing. Mark Unavailable if you have no suitable input method.'),
    @('Trackpad',
      'With the trackpad, drag each slider left and right. In Slint the order from the top is Scroll, Zoom, Selection width. In egui also try a two-finger scroll over the timeline.',
      'Clips and notes move sideways, their spacing changes and the blue selection changes width. Dragging stops when you lift your finger.'),
    @('Pen',
      'If you have a compatible pen and digitizer, tap a numbered button and drag each slider using the pen. Lift the pen and move it without touching the display.',
      'One tap advances one number. The three drags update the timeline and stop on lift. Mark Unavailable if you have no pen.'),
    @('Display scaling',
      'Note the current scale in Settings > System > Display. If convenient, try 100%, 150% and 200% where available, reopening the prototype at each scale. Restore the original scale. Skip changes that would interrupt your work.',
      'Check both titles and all controls for clipped text or misplaced clicks. Record the scales tried. Close the prototype windows, then choose the other prototype above or save and close.')
)

[xml]$xaml = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'ui-checks.xaml') -Raw
$window = [Windows.Markup.XamlReader]::Load([Xml.XmlNodeReader]::new($xaml))
$ui = @{}
foreach ($element in $xaml.SelectNodes('//*[@Name]')) {
    $key = $element.GetAttribute('Name')
    $ui[$key] = $window.FindName($key)
}
$ui.Toolkit.ItemsSource = $tools
$ui.Result.ItemsSource = $choices
$ui.Location.Text = "Saved locally on navigation and close.  $path"
$review = [pscustomobject]@{
    toolkit = 0
    egui = [pscustomobject]@{ position = 0; checks = @() }
    Slint = [pscustomobject]@{ position = 0; checks = @() }
}
foreach ($tool in $tools) {
    $review.$tool.checks = @(foreach ($item in $steps) {
        [pscustomobject]@{ name = $item[0]; result = 'Pending'; notes = '' }
    })
}
function Read-AlujoReview {
    $data = Get-Content -LiteralPath $path -Encoding UTF8 -Raw | ConvertFrom-Json
    if ($data.toolkit -notin 0,1) { throw "Unknown prototype in $path" }
    foreach ($tool in $tools) {
        $group = $data.$tool
        if ($group.checks.Count -ne $steps.Count -or $group.position -notin (0..($steps.Count-1))) {
            throw "Unexpected check list in $path"
        }
        for ($i = 0; $i -lt $steps.Count; $i++) {
            if ($group.checks[$i].name -ne $steps[$i][0] -or $group.checks[$i].result -notin $choices) {
                throw "Unexpected check in $path"
            }
        }
    }
    $data
}
function Save-AlujoReview {
    $tool = $tools[$review.toolkit]
    $group = $review.$tool
    $check = $group.checks[$group.position]
    $check.result = $ui.Result.SelectedItem
    $check.notes = $ui.Notes.Text
    $json = $review | ConvertTo-Json -Depth 6
    $temp = "$path.tmp"
    [IO.File]::WriteAllText($temp, $json, [Text.UTF8Encoding]::new($false))
    if ([IO.File]::Exists($path)) {
        [IO.File]::Replace($temp, $path, "$path.bak")
    } else {
        [IO.File]::Move($temp, $path)
    }
}
function Show-AlujoStep {
    $tool = $tools[$review.toolkit]
    $group = $review.$tool
    $i = $group.position
    $check = $group.checks[$i]
    $ui.Step.Text = "$tool    /    Check $($i+1) of $($steps.Count)"
    $ui.Heading.Text = $check.name
    $ui.Action.Text = $steps[$i][1]
    $ui.Expected.Text = $steps[$i][2]
    $ui.Result.SelectedItem = $check.result
    $ui.Notes.Text = $check.notes
    $ui.Prev.IsEnabled = $i -gt 0
    $ui.Next.IsEnabled = $i -lt $steps.Count - 1
    $ui.Launch.Content = "Open $tool"
    $ui.Page.ScrollToTop()
    Update-AlujoProgress
}
function Update-AlujoProgress {
    $tool = $tools[$review.toolkit]
    $group = $review.$tool
    $pending = @($group.checks | Where-Object result -eq 'Pending').Count
    if ($group.checks[$group.position].result -eq 'Pending') { $pending-- }
    if ($ui.Result.SelectedItem -eq 'Pending') { $pending++ }
    $ui.Progress.Text = "$tool    /    $pending pending"
}
function Move-AlujoStep([int]$delta) {
    Save-AlujoReview
    $tool = $tools[$review.toolkit]
    $review.$tool.position += $delta
    Show-AlujoStep
}
$lock = [IO.File]::Open((Join-Path $folder 'review.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
try {
    if (Test-Path -LiteralPath $path) { $review = Read-AlujoReview }
    $ui.Toolkit.SelectedIndex = $review.toolkit
    Show-AlujoStep
    $ui.Result.Add_SelectionChanged({ Update-AlujoProgress })
    $ui.Toolkit.Add_SelectionChanged({
        Save-AlujoReview
        $review.toolkit = $ui.Toolkit.SelectedIndex
        Show-AlujoStep
    })
    $ui.Prev.Add_Click({ Move-AlujoStep -1 })
    $ui.Next.Add_Click({ Move-AlujoStep 1 })
    $ui.Done.Add_Click({ $window.Close() })
    $window.Add_Closing({
        param($sender,$eventArgs)
        try { Save-AlujoReview } catch {
            $eventArgs.Cancel = $true
            [void][Windows.MessageBox]::Show($_.Exception.Message, 'Unable to save review')
        }
    })
    $ui.Launch.Add_Click({
        $tool = $tools[$review.toolkit].ToLowerInvariant()
        Start-Process -FilePath $exe -ArgumentList $tool,'inspect' -WindowStyle Normal
    })
    if ($SelfTest) {
        if ($ui.Prev.IsEnabled -or !$ui.Next.IsEnabled) { throw 'Wrong initial navigation' }
        foreach ($index in 1..($steps.Count-1)) {
            Move-AlujoStep 1
            if ($ui.Heading.Text -ne $steps[$index][0] -or !$ui.Action.Text -or !$ui.Expected.Text) {
                throw "Missing content at step $index"
            }
        }
        if ($ui.Next.IsEnabled) { throw 'Next should stop at the last check' }
        while ($ui.Prev.IsEnabled) { Move-AlujoStep -1 }
        $ui.Notes.Text = "Sample $([char]0x00E9)"
        $ui.Result.SelectedIndex = 2
        Move-AlujoStep 1
        $ui.Toolkit.SelectedIndex = 1
        if ($ui.Notes.Text -or $ui.Result.SelectedIndex -ne 0) { throw 'Mixed prototype responses' }
        $ui.Result.SelectedIndex = 3
        $ui.Toolkit.SelectedIndex = 0
        Move-AlujoStep -1
        Save-AlujoReview
        $saved = Read-AlujoReview
        if ($saved.egui.checks[0].result -ne 'Issue' -or $saved.Slint.checks[0].result -ne 'Unavailable' -or
            $saved.egui.checks[0].notes -ne "Sample $([char]0x00E9)" -or $ui.Notes.Text -ne $saved.egui.checks[0].notes) {
            throw 'Review round trip failed'
        }
        Write-Output 'Review navigation, toolkit isolation, Unicode and saved results passed.'
    } else {
        [void]$window.ShowDialog()
    }
} finally {
    $lock.Dispose()
}
