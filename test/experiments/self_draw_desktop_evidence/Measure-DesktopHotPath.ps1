[CmdletBinding()]
param(
    [string]$Baseline = '827216c',
    [string]$Candidate,
    [switch]$CandidateFirst,
    [switch]$PaintControl,
    [ValidatePattern('^[a-zA-Z0-9_-]+$')]
    [string]$RunName = ('run-' + (Get-Date -Format 'yyyyMMdd-HHmmssfff'))
)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$work = Join-Path $project "target/self-draw-perf-check/$RunName"
$out = Join-Path $project "test/output/self-draw-desktop/perf-refactor-check/$RunName"
$target = Join-Path $project 'target/self-draw-perf-check/build'
if ((Test-Path -LiteralPath $work) -or (Test-Path -LiteralPath $out)) {
    throw "Run '$RunName' already exists; choose a new name."
}
$null = New-Item -ItemType Directory -Force -Path $work, $out

function Assert-Exit([string]$Command) {
    if ($LASTEXITCODE -ne 0) { throw "$Command failed ($LASTEXITCODE)." }
}
function Patch-Once([string]$Path, [string]$Before, [string]$After) {
    $source = [IO.File]::ReadAllText($Path)
    if ([regex]::Matches($source, [regex]::Escape($Before)).Count -ne 1) {
        throw "Expected exactly one test injection seam in $Path."
    }
    [IO.File]::WriteAllText($Path, $source.Replace($Before, $After))
}

function Measure-Revision([string]$Ref, [string]$Tag) {
    $revision = (& git -C $project rev-parse --verify ('{0}^{{commit}}' -f $Ref)).Trim()
    Assert-Exit 'git rev-parse'
    $archive = Join-Path $work "$Tag.tar"
    $checkout = Join-Path $work $Tag
    $results = Join-Path $out $Tag
    $null = New-Item -ItemType Directory -Path $checkout, $results
    & git -C $project archive --format=tar "--output=$archive" $revision
    Assert-Exit 'git archive'
    & tar -xf $archive -C $checkout
    Assert-Exit 'tar'

    $experiment = Join-Path $checkout 'test/experiments/self_draw_desktop'
    $window = Join-Path $experiment 'window'
    $layer = Join-Path $experiment 'render/layered.rs'
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'perf_probe.rs') -Destination (Join-Path $window 'perf_probe.rs')
    Add-Content -LiteralPath (Join-Path $window 'drag_hwnd_check.rs') -Value @'

#[path = "perf_probe.rs"]
mod perf_probe;
'@
    # Both measured builds expose the raw D2D backing bytes only when sampling
    # frame equivalence. No capture, hashing or pixel work is timed.
    Patch-Once $layer '    dc: HDC,' @'
    dc: HDC,
    #[cfg(test)]
    probe_bits: *const u8,
'@
    Patch-Once $layer '                dc,' @'
                dc,
                #[cfg(test)]
                probe_bits: bits.cast(),
'@
    Add-Content -LiteralPath $layer -Value @'

#[cfg(test)]
impl Layer {
    pub(super) fn perf_probe_pixels(&self) -> &[u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(
                self.probe_bits,
                (self.size.cx as usize) * (self.size.cy as usize) * 4,
            )
        }
    }
}
'@
    Add-Content -LiteralPath (Join-Path $experiment 'render.rs') -Value @'

#[cfg(test)]
impl Render {
    pub(crate) fn perf_probe_pixels(&self) -> &[u8] {
        self.layered.as_ref().unwrap().perf_probe_pixels()
    }
}
'@

    $previousResults = $env:SELF_DRAW_PERF_OUTPUT
    $previousControl = $env:SELF_DRAW_PERF_PAINT_CONTROL
    try {
        $env:SELF_DRAW_PERF_OUTPUT = $results
        $env:SELF_DRAW_PERF_PAINT_CONTROL = if ($PaintControl) { '1' }
        Push-Location -LiteralPath $checkout
        try {
            & cargo test --locked --offline --release --target-dir $target --example self_draw_desktop desktop_hot_path_probe -- --ignored --nocapture 2>&1 |
                Tee-Object -FilePath (Join-Path $results 'run.log') | Out-Host
            Assert-Exit 'cargo test'
        } finally { Pop-Location }
    } finally {
        $env:SELF_DRAW_PERF_OUTPUT = $previousResults
        $env:SELF_DRAW_PERF_PAINT_CONTROL = $previousControl
    }
    if (!(Test-Path -LiteralPath (Join-Path $results 'result.json'))) {
        throw "No measured result for $Tag; the target test did not run."
    }
    $report = Get-Content -LiteralPath (Join-Path $results 'result.json') -Raw | ConvertFrom-Json -AsHashtable
    $report['revision'] = $revision
    return $report
}
function Middle($Numbers) {
    $sorted = @($Numbers | Sort-Object)
    return [double]$sorted[[int][math]::Floor($sorted.Count / 2)]
}
function Metric([System.Collections.IDictionary]$ByRound) {
    return [ordered]@{
        medianNs = [Math]::Round((Middle $ByRound.ns_per_op_rounds), 1)
        minNs = [Math]::Round([double](($ByRound.ns_per_op_rounds | Measure-Object -Minimum).Minimum), 1)
        maxNs = [Math]::Round([double](($ByRound.ns_per_op_rounds | Measure-Object -Maximum).Maximum), 1)
        rustAllocCalls = $ByRound.rust_alloc_calls_batch / $ByRound.iterations_per_round
        rustAllocatedBytes = $ByRound.rust_requested_bytes_batch / $ByRound.iterations_per_round
    }
}

if (-not ('DesktopHotPathBytes' -as [type])) {
Add-Type -TypeDefinition @'
using System;
public static class DesktopHotPathBytes {
    public static long PaintedPixels(byte[] bytes) {
        long count = 0;
        // The live renderer deliberately clears to alpha 1 for hit-testing.
        for (int i = 3; i < bytes.Length; i += 4)
            if (bytes[i] > 1) count++;
        return count;
    }
    public static long ChangedPixels(byte[] a, byte[] b) {
        if (a.Length != b.Length || (a.Length % 4) != 0)
            throw new ArgumentException("BGRA lengths must match");
        long changed = 0;
        for (int i = 0; i < a.Length; i += 4)
            if (a[i] != b[i] || a[i+1] != b[i+1] || a[i+2] != b[i+2] || a[i+3] != b[i+3]) changed++;
        return changed;
    }
}
'@
}

if ($CandidateFirst -and $Candidate) {
    $new = Measure-Revision $Candidate 'candidate'
    $base = Measure-Revision $Baseline 'baseline'
} else {
    $base = Measure-Revision $Baseline 'baseline'
    $new = if ($Candidate) { Measure-Revision $Candidate 'candidate' }
}
$framePrefix = if ($PaintControl) { 'n168' } else { 'n84' }
function Between-Stages([string]$Tag) {
    return [DesktopHotPathBytes]::ChangedPixels(
        [IO.File]::ReadAllBytes((Join-Path $out "$Tag/$framePrefix-hover.bgra")),
        [IO.File]::ReadAllBytes((Join-Path $out "$Tag/$framePrefix-drag.bgra"))
    )
}
$compare = [ordered]@{
    environment = [ordered]@{
        windows = [Environment]::OSVersion.Version.ToString()
        architecture = [Environment]::GetEnvironmentVariable('PROCESSOR_ARCHITECTURE')
        processor = [Environment]::GetEnvironmentVariable('PROCESSOR_IDENTIFIER')
        rust = (& rustc --version)
        mode = 'release, one warm-up, seven timed batches, one separately metered Rust allocator batch'
        work_area = $base.window_client_size
        input = 'synchronous Win32 messages on isolated inactive Desktop; paint via production Direct2D + UpdateLayeredWindow, not display FPS'
    }
    baseline = $base.revision
    candidate = if ($new) { $new.revision }
    candidateFirst = [bool]$CandidateFirst
    paintControl = [bool]$PaintControl
    changedFromHoverToDrag = [ordered]@{
        baseline = Between-Stages 'baseline'
        candidate = if ($new) { Between-Stages 'candidate' }
    }
    frames = foreach ($frame in "$framePrefix-hover","$framePrefix-drag") {
        $left = [IO.File]::ReadAllBytes((Join-Path $out "baseline/$frame.bgra"))
        $right = if ($new) { ,([IO.File]::ReadAllBytes((Join-Path $out "candidate/$frame.bgra"))) }
        [ordered]@{
            frame = $frame; pixels = $left.Length / 4
            baselinePaintedPixels = [DesktopHotPathBytes]::PaintedPixels($left)
            candidatePaintedPixels = if ($new) { [DesktopHotPathBytes]::PaintedPixels($right) }
            changedPixels = if ($new) { [DesktopHotPathBytes]::ChangedPixels($left, $right) }
        }
    }
    profiles = for ($i=0; $i -lt $base.profiles.Count; $i++) {
        $b = $base.profiles[$i]
        $n = if ($new) { $new.profiles[$i] }
        [ordered]@{
            items = $b.items; actualWindowDpi = $b.actual_window_dpi
            sameStates = if ($new) {
                ($b.states | ConvertTo-Json -Depth 40 -Compress) -ceq ($n.states | ConvertTo-Json -Depth 40 -Compress)
            }
            metrics = foreach ($key in $b.metrics.Keys) {
                $bm = Metric $b.metrics[$key]
                $nm = if ($new) { Metric $n.metrics[$key] }
                [ordered]@{
                    phase = $key; baseline = $bm; candidate = $nm
                    candidateToBaseline = if ($new) { [Math]::Round($nm.medianNs / $bm.medianNs, 4) }
                }
            }
        }
    }
}
$compare | ConvertTo-Json -Depth 12 | Tee-Object -FilePath (Join-Path $out 'comparison.json')
if (@($compare.frames | Where-Object { $_.baselinePaintedPixels -eq 0 -or ($new -and $_.changedPixels -ne 0) }).Count -or
    $compare.changedFromHoverToDrag.baseline -eq 0 -or ($new -and $compare.changedFromHoverToDrag.candidate -eq 0)) {
    throw "Missing or changed frame backing; see $out/comparison.json."
}
if ($new -and @($compare.profiles | Where-Object { -not $_.sameStates }).Count) {
    throw "Different measured input/output states; see $out/comparison.json."
}
