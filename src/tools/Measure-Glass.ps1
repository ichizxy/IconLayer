#requires -Version 5.1
<#
.SYNOPSIS
Compare Day Dock motion with no source and a synthetic 30 Hz texture.
.EXAMPLE
.\src\tools\Measure-Glass.ps1
.EXAMPLE
.\src\tools\Measure-Glass.ps1 -Renderer CPU
.\src\tools\Measure-Glass.ps1 -Renderer D3D11
.EXAMPLE
$run = .\src\tools\Measure-Glass.ps1 -Layout Reference -Json | ConvertFrom-Json
Import-Csv $run.cases[1].csv | Where-Object phase -eq active
.DESCRIPTION
Release, private non-input desktop, generated files. Adaptive uses 34 items
on one work area (at least 864 x 480 DIP). Reference uses 91 items on two
144 DPI displays, 5120 x 1440 total. No player, capture or area reduction.

Each case warms up for 600 ms, then hovers over 40 Dock targets at 80 ms
intervals. Only these 3.2 seconds enter nearest-rank P95. Gap is between
changed Dock icon widths within one input step. Draw + ULW includes every
upload. First upload and first width change are relative to sending a move;
the latter can include ongoing motion. Neither is DWM presentation time.
The pixels column counts changes at a fixed point in the submitted DIB,
not READY notifications. Source and input then stop; after 700 ms to settle
the probe checks for no animation ticks or uploads over at least 1100 ms.

CSV: one row per successful upload. Times are microseconds from case start
or durations. w0..w9 are physical Dock icon widths; colour is the DIB sample.
bg_paint marks a texture in flight when WM_PAINT begins; bg_pixel marks
a colour change. A READY message can defer the texture to a later paint.
gpu_patches counts completed hardware readbacks in the active phase only.
The renderer is a request; zero patches means no hardware work completed.
#>
[CmdletBinding(PositionalBinding=$false)]
param(
    [ValidateSet('Adaptive','Reference')] [string] $Layout = 'Adaptive',
    [ValidateSet('Auto','CPU','D3D11')] [string] $Renderer = 'Auto',
    [switch] $Json
)
$ErrorActionPreference = 'Stop'

function Get-P95([long[]] $Values) {
    if (!$Values.Count) { throw 'No timing samples.' }
    [array]::Sort($Values)
    $Values[[Math]::Ceiling($Values.Count * 0.95) - 1] / 1000
}

function Get-FirstDelays($Rows) {
    $last = 0
    foreach ($row in $Rows) {
        if ([int]$row.step -ne $last) {
            $last = [int]$row.step
            [long]$row.t_us - [long]$row.send_us
        }
    }
}

function Measure-Case($Csv, $Status) {
    $rows = @(Import-Csv -LiteralPath $Csv | Where-Object phase -eq active)
    $moves = @($rows | Where-Object moved -eq 1)
    $pixels = @($rows | Where-Object bg_pixel -eq 1).Count
    if (!$rows.Count -or $moves.Count -ne [int]$Status.moved -or $pixels -ne [int]$Status.pixels) {
        throw "Missing or inconsistent active samples: $Csv"
    }
    if ([long]$Status.idle_us -lt 1100000 -or $Status.idle_ticks -ne '0' -or $Status.idle_uploads -ne '0') {
        throw "Missing or non-silent idle window: $Csv"
    }
    $gaps = @(for ($i = 1; $i -lt $moves.Count; $i++) {
        if ($moves[$i].step -eq $moves[$i-1].step) {
            [long]$moves[$i].t_us - [long]$moves[$i-1].t_us
        }
    })
    $uploads = @(Get-FirstDelays $rows)
    $responses = @(Get-FirstDelays $moves)
    [pscustomobject][ordered]@{
        case = $Status.case; csv = $Csv
        inputs = [int]$Status.inputs; uploads = $rows.Count; moved = $moves.Count
        ready = [int]$Status.ready; background_paints = @($rows | Where-Object bg_paint -eq 1).Count
        pixels = $pixels; gpu_patches = [int]$Status.gpu_patches
        ticks = [int]$Status.ticks; fallback_ticks = [int]$Status.fallback
        same_input_gaps = $gaps.Count; same_input_gap_p95_ms = Get-P95 $gaps
        draw_ulw_p95_ms = Get-P95 $rows.total_us
        upload_responses = $uploads.Count; first_upload_p95_ms = Get-P95 $uploads
        width_responses = $responses.Count; first_width_p95_ms = Get-P95 $responses
        idle_ms = [long]$Status.idle_us / 1000
        idle_ticks = [int]$Status.idle_ticks; idle_uploads = [int]$Status.idle_uploads
    }
}

$previous = $env:ICON_LAYER_GLASS_LAYOUT
$previousGpu = $env:ICON_LAYER_GPU
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..\..')
try {
    $env:ICON_LAYER_GPU = @{ Auto = 'auto'; CPU = '0'; D3D11 = '1' }[$Renderer]
    $env:ICON_LAYER_GLASS_LAYOUT = $Layout.ToLowerInvariant()
    $test = 'check::perf::containers::glass::dock_sweep'
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $log = & cargo test --manifest-path src/Cargo.toml --target-dir $target --bin icon-layer `
        --locked --offline -j2 --release $test -- --exact --ignored --nocapture --test-threads=1
    $code = $LASTEXITCODE
    Write-Verbose ($log -join [Environment]::NewLine)
    $session = [ordered]@{
        scope = 'Private HWND UpdateLayeredWindow, not DWM'
        layout = $Layout; profile = 'release'; renderer = $Renderer; active_ms = 3200; synthetic_hz = 30
    }
    $closed = $false
    $status = @{}
    $dir = $null
    switch -Regex ($log) {
        '^fixture=(target/unit/sync-motion-glass-\d+-\d+(-\d+)?)$' { $dir = $Matches[1] }
        '^surface=\((\d+), (\d+)\), items=(\d+)$' {
            $session.surface = "$($Matches[1])x$($Matches[2])"
            $session.items = [int]$Matches[3]
        }
        '^monitors=(\d+) target_dpi=(\d+)$' {
            $session.monitors = [int]$Matches[1]
            $session.target_dpi = [int]$Matches[2]
        }
        '^design=Day$' { $session.design = 'Day' }
        '^case=(none|motion) ' {
            $status[$Matches[1]] = ConvertFrom-StringData ($_ -replace ' ', [Environment]::NewLine)
        }
        ('"unit":"desktop_closed","test":"' + $test + '"') { $closed = $true }
    }
    if ($code -or !$closed -or !$dir -or !$session.design -or !$session.surface -or
        !$session.target_dpi -or !$status.none -or !$status.motion) {
        throw ("Incomplete $Layout probe (cargo $code). " + ($log -join [Environment]::NewLine))
    }
    $dir = (Resolve-Path -LiteralPath $dir).ProviderPath
} finally {
    $env:ICON_LAYER_GLASS_LAYOUT = $previous
    $env:ICON_LAYER_GPU = $previousGpu
    Pop-Location
}

$log | Set-Content -LiteralPath (Join-Path $dir 'probe.log') -Encoding UTF8
$session.cases = @(foreach ($name in 'none','motion') {
    Measure-Case (Join-Path $dir "$name.csv") $status[$name]
})
$report = $session | ConvertTo-Json -Depth 4
$report | Set-Content -LiteralPath (Join-Path $dir 'summary.json') -Encoding UTF8
if ($Json) { $report; return }

"$Layout | Day | $Renderer | $($session.surface) | $($session.target_dpi) DPI | $($session.items) items"
'P95 ms | same-input width gap, draw + ULW, input to first upload / width change'
$session.cases | Format-Table case,uploads,moved,pixels,gpu_patches,
    @{L='Gap';E='same_input_gap_p95_ms';F='F3'},@{L='Draw+ULW';E='draw_ulw_p95_ms';F='F3'},
    @{L='First ULW';E='first_upload_p95_ms';F='F3'},@{L='First width';E='first_width_p95_ms';F='F3'} -AutoSize
'Private HWND (not DWM) | motion: synthetic 30 Hz | both idle: 0 ticks, 0 uploads in 1.1 s'
$dir
