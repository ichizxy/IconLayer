#requires -Version 5.1
<#
.SYNOPSIS
Measure successful HWND submissions on a private non-input desktop.
.EXAMPLE
.\src\tools\Measure-Motion.ps1 -Design Frost -BudgetHz 120
.EXAMPLE
$run = .\src\tools\Measure-Motion.ps1 -Layout Reference -Dev -Json | ConvertFrom-Json
.\src\tools\Measure-Motion.ps1 -Csv $run.csv -BudgetHz 240
.DESCRIPTION
Release by default. Adaptive places 34 items on one work area (864 x 480 DIP
minimum). Reference requires the original dual 144 DPI, 5120 x 1440 layout,
91 items and a cross-display drag. Both use a real layered window and queue.
BudgetHz only changes the comparison, never the display or timer. Times end
at UpdateLayeredWindow, not DWM presentation. An over-budget gap does not
prove a dropped frame. Within each scene/run, other submissions interrupt
timer gaps; wakes without submissions do not. mean_hz divides gap count by
total gap seconds for submissions and wakes. Percentiles use nearest rank.
Only raw layered_motion frames.csv is supported, not offline Export-Motion.
Design selects the installed Board (default Island), not a saved preference.
CSV alone cannot verify the design, fixture, build, idle or blank-pointer checks.
#>
[CmdletBinding(DefaultParameterSetName='Live', PositionalBinding=$false)]
param(
    [Parameter(ParameterSetName='Live')]
    [ValidateSet('Adaptive','Reference')] [string] $Layout = 'Adaptive',
    [Parameter(ParameterSetName='Live')]
    [ArgumentCompleter({ param($command,$parameter,$word) (& "$PSScriptRoot\Get-MotionDesign.ps1").variant -like "$word*" })]
    [ValidateScript({ [bool](& "$PSScriptRoot\Get-MotionDesign.ps1" -Design $_) })]
    [string] $Design = 'Island',
    [Parameter(ParameterSetName='Live')] [switch] $Dev,
    [Parameter(Mandatory,ParameterSetName='Import')] [string] $Csv,
    [ValidateRange(24,480)] [int] $BudgetHz = 144,
    [switch] $Json
)

$ErrorActionPreference = 'Stop'
$session = $null
if ($PSCmdlet.ParameterSetName -eq 'Live') {
    $theme = & "$PSScriptRoot\Get-MotionDesign.ps1" -Design $Design
    $session = [ordered]@{ layout = $Layout; profile = 'release' }
    $profileArgs = @('--release')
    if ($Dev) { $profileArgs = @(); $session.profile = 'dev' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $previous = $env:ICON_LAYER_SHELF_FRAMES
    $previousDesign = $env:ICON_LAYER_MOTION_DESIGN
    Push-Location -LiteralPath (Join-Path $PSScriptRoot '..\..')
    try {
        $env:ICON_LAYER_SHELF_FRAMES = if ($Layout -eq 'Adaptive') { 'adaptive' } else { '1' }
        $env:ICON_LAYER_MOTION_DESIGN = $theme.id
        $case = 'check::perf::containers::layered_motion'
        $log = & cargo test @profileArgs --manifest-path src/Cargo.toml --target-dir $target --locked --offline -j2 `
            $case -- --exact --nocapture --test-threads=1
        $exitCode = $LASTEXITCODE
        Write-Verbose ($log -join [Environment]::NewLine)
        $closed = $false
        switch -Regex ($log) {
            'fixture=(target/sync-shelf-frames-\d+-\d+(-\d+)?)$' { $Csv = "$($Matches[1])/frames.csv" }
            '^design=(\w+)$' { $session.design = $Matches[1] }
            '^surface=\((\d+), (\d+)\), items=(\d+)$' {
                $session.surface = "$($Matches[1])x$($Matches[2])"
                $session.items = [int]$Matches[3]
            }
            '^monitors=(\d+) target_dpi=(\d+)$' {
                $session.monitors = [int]$Matches[1]
                $session.target_dpi = [int]$Matches[2]
            }
            '^idle_us=(\d+) animation_ticks=(\d+) submitted=(\d+)$' {
                $session.idle_ms = [long]$Matches[1] / 1000
                $session.idle_ticks = [int]$Matches[2]
                $session.idle_submitted = [int]$Matches[3]
            }
            '^blank_moves=(\d+) submitted=(\d+)$' {
                $session.blank_moves = [int]$Matches[1]
                $session.blank_submitted = [int]$Matches[2]
            }
            '"unit":"desktop_closed","test":"check::perf::containers::layered_motion"' { $closed = $true }
        }
        if ($exitCode -or !$closed -or !$Csv -or !$session.surface -or !$session.target_dpi -or
            !$session.idle_ms -or !$session.blank_moves -or $session.design -cne $theme.variant) {
            throw ("Incomplete $Layout probe (cargo $exitCode). " + ($log -join [Environment]::NewLine))
        }
        $Csv = (Resolve-Path -LiteralPath $Csv).ProviderPath
    } finally {
        $env:ICON_LAYER_SHELF_FRAMES = $previous
        $env:ICON_LAYER_MOTION_DESIGN = $previousDesign
        Pop-Location
    }
} else {
    $Csv = (Resolve-Path -LiteralPath $Csv).ProviderPath
}

# Trace writes unquoted integers. Check blanks before conversion (PowerShell
# otherwise treats missing fields as zero). A tick need not have a timer row.
$lines = [IO.File]::ReadAllLines($Csv)
if ($lines.Length -lt 2 -or $lines[0] -cne 'scene,run,source,frame,at_us,total_us,queue_us,pre_draw_us,draw_us,ulw_us') {
    throw "Expected layered_motion frames.csv (not an offline export): $Csv"
}
$runs = [ordered]@{ merge=0; page=0..5; fold=0,2,4; open=1,3,5; dock=0..4; reverse=0,1; leave=0 }
$missing = @{}
foreach ($name in $runs.Keys) {
    foreach ($index in $runs[$name]) { $missing["$name/$index"] = $true }
}
$lastAt = $lastFrame = 0
$segment = ''
$rows = foreach ($line in $lines[1..($lines.Length-1)]) {
    $scene,$run,$source,$frame,$at,$total,$queue,$pre,$draw,$ulw = $line.Split(',')
    if ($line -cnotmatch '^[a-z]+,[0-9]+,(tick,,[0-9]+,,,,,|(input|send|timer|other),[0-9]+,[0-9]+,[0-9]+,[0-9]*,[0-9]+,[0-9]+,[0-9]+)$' -or
        [long]$at -lt $lastAt -or ($scene -eq 'drag' -and $source -ne 'input') -or
        ($scene -notin 'warm','drag','blank' -and [int]$run -notin $runs[$scene])) {
        throw "Invalid or unordered trace row: $line"
    }
    $lastAt = [long]$at
    if ($segment -ne "$scene/$run") {
        $segment = "$scene/$run"
        $lastTick = $lastTimer = $pending = $nextFrame = $null
    }
    $gap = $null
    if ($source -eq 'tick') {
        $missing.Remove($segment)
        if ($null -ne $lastTick) { $gap = $lastAt - $lastTick }
        $pending = $lastTick = $lastAt
    } else {
        # Individual durations are rounded up to whole microseconds.
        $excess = [long]$queue + [long]$pre + [long]$draw + [long]$ulw - [long]$total
        if ([long]$frame -le $lastFrame -or ($source -eq 'input') -ne [bool]$queue -or
            $excess -lt 0 -or $excess -gt 3 -or $scene -eq 'blank') {
            throw "Invalid submission: $line"
        }
        # Trace::observe records every submission (timer or other). A tick
        # alone consumes no ID; separate input/send probes may skip IDs.
        if ($source -in 'timer','other' -and $null -ne $nextFrame -and [long]$frame -ne $nextFrame) {
            throw "Missing submission in ${segment}: expected frame $nextFrame, got $frame."
        }
        $lastFrame = [long]$frame
        $nextFrame = $lastFrame + 1
        if ($source -eq 'timer') {
            if ($null -eq $pending -or [Math]::Abs($lastAt - $pending - [long]$total) -gt 1) {
                throw "Missing or mismatched timer wake: $line"
            }
            if ($null -ne $lastTimer) { $gap = $lastAt - $lastTimer }
            $lastTimer = $lastAt
        } else {
            $lastTimer = $null
        }
        $pending = $null
    }
    if ($scene -in 'warm','blank') { continue }
    [pscustomobject]@{
        scene = $scene; source = $source; gap = $gap; total = [long]$total
        draw = [long]$draw; ulw = [long]$ulw; stage = [long]$draw + [long]$ulw
    }
}

function Get-Timing($name, $values, [switch]$Interval) {
    [long[]]$us = @($values | Where-Object { $null -ne $_ })
    [array]::Sort($us)
    $n = $us.Length
    $median = if ($n) { $us[[Math]::Ceiling($n * 0.50)-1] / 1000 }
    $tail = if ($n) { $us[[Math]::Ceiling($n * 0.95)-1] / 1000 }
    $metric = [ordered]@{
        series = $name; n = $n; p50_ms = $median; p95_ms = $tail
        over_budget = @($us -gt (1000000.0 / $BudgetHz)).Count
    }
    if ($Interval) {
        $elapsed = ($us | Measure-Object -Sum).Sum
        $metric.mean_hz = if ($elapsed -gt 0) { $n * 1000000.0 / $elapsed }
    }
    [pscustomobject]$metric
}

$drag = @($rows | Where-Object scene -eq 'drag')
$timer = @($rows | Where-Object source -eq 'timer')
$ticks = @($rows | Where-Object source -eq 'tick')
if ($missing.Count) { throw "Missing animation runs: $($missing.Keys -join ', ')" }
if ($drag.Count -ne 100 -or !$timer.Count) {
    throw "Incomplete trace: expected 100 drag inputs and timer submissions."
}
$metrics = @(
    Get-Timing 'timer.draw' $timer.draw
    Get-Timing 'timer.ulw' $timer.ulw
    Get-Timing 'timer.draw+ulw' $timer.stage
    Get-Timing 'timer.submit_gap' $timer.gap -Interval
    Get-Timing 'tick.gap' $ticks.gap -Interval
    Get-Timing 'drag.post_to_ulw' $drag.total
)
$byScene = foreach ($name in $runs.Keys) {
    $frames = @($timer | Where-Object scene -eq $name)
    Get-Timing $name $frames.stage
}
$budget = [Math]::Round(1000.0 / $BudgetHz, 4)
$unpaired = $ticks.Count - $timer.Count
if ($Json) {
    [ordered]@{
        scope = 'HWND UpdateLayeredWindow (not DWM)'; csv = $Csv; session = $session
        budget_hz = $BudgetHz; budget_ms = $budget; metrics = $metrics
        ticks = $ticks.Count; ticks_without_submission = $unpaired; scene_draw_ulw = $byScene
    } | ConvertTo-Json -Depth 5
} else {
    "HWND UpdateLayeredWindow (not DWM) | comparison only: $BudgetHz Hz / $budget ms"
    if ($session) {
        "$Layout $($session.profile) | $($session.design) | $($session.surface) | $($session.monitors) display(s), target $($session.target_dpi) DPI | $($session.items) items"
        "Idle $($session.idle_ms) ms: $($session.idle_ticks) ticks, $($session.idle_submitted) submissions | $($session.blank_moves) blank moves: $($session.blank_submitted) submissions"
    } else { 'CSV only: design, build, layout, idle and blank checks unknown.' }
    "$($ticks.Count) animation ticks, $unpaired without a timer submission"
    'mean_hz: timer submissions/s or wakes/s. Over-budget gaps do not establish dropped frames.'
    $columns = 'series','n',@{Expression='p50_ms'; FormatString='{0:F3}'},
        @{Expression='p95_ms'; FormatString='{0:F3}'},'over_budget'
    $metrics | Format-Table ($columns + @{Expression='mean_hz'; FormatString='{0:F2}'}) -AutoSize
    'Timer draw + ULW by scene'
    $byScene | Format-Table $columns -AutoSize
    $Csv
}
