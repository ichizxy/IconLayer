[CmdletBinding()]
param(
    [string]$Baseline='b5e56d7',
    [string]$Candidate,
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$RunName=('run-'+(Get-Date -Format 'yyyyMMdd-HHmmssfff')),
    [switch]$CandidateOnly,
    [switch]$Game
)
$ErrorActionPreference='Stop'
if ($CandidateOnly -and !$Candidate) { throw 'CandidateOnly requires an explicit candidate revision.' }
$repo=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$out=Join-Path $repo "test/output/desktop-drawing/dpi-icon-check/$RunName"
$work=Join-Path $repo "target/desktop-dpi-icon-check/$RunName"
if ((Test-Path -LiteralPath $out) -or (Test-Path -LiteralPath $work)) { throw 'Use a new run name.' }
$null=New-Item -ItemType Directory -Path $out,$work
function Check([string]$Name) {
    if ($LASTEXITCODE -ne 0) { throw "$Name failed: $LASTEXITCODE" }
}
function Inject([string]$File,[string]$Anchor,[string]$Text) {
    $current=[IO.File]::ReadAllText($File)
    if ([regex]::Matches($current,[regex]::Escape($Anchor)).Count -ne 1) { throw "Ambiguous anchor in $File" }
    [IO.File]::WriteAllText($File,$current.Replace($Anchor,$Text))
}
function Run([string]$Revision,[string]$Label) {
    $dir=Join-Path $work $Label
    $archive=Join-Path $work "$Label.tar"
    $target=Join-Path $work "build-$Label"
    $destination=Join-Path $out $Label
    $null=New-Item -ItemType Directory -Path $dir,$destination
    $rev=(& git -C $repo rev-parse --verify ('{0}^{{commit}}' -f $Revision)).Trim()
    Check 'git rev-parse'
    & git -C $repo archive "--output=$archive" --format=tar $rev
    Check 'git archive'
    & tar -xf $archive -C $dir
    Check 'tar'
    $pattern=Join-Path $dir 'test/experiments/self_draw_desktop'
    # Put the common engine directly into the archived test example so it
    # tests the same DPI-awareness manifest as both production programs.
    $engine=[IO.File]::ReadAllText((Join-Path $pattern 'engine.rs'))
    [IO.File]::WriteAllText((Join-Path $pattern 'main.rs'),$engine+[Environment]::NewLine+'fn main() {}'+[Environment]::NewLine)
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'dpi_icon_probe.rs') -Destination (Join-Path $pattern 'window/dpi_icon_probe.rs')
    Add-Content -LiteralPath (Join-Path $pattern 'window.rs') @'

#[cfg(test)]
#[path = "window/dpi_icon_probe.rs"]
mod dpi_icon_probe;
'@
    Add-Content -LiteralPath (Join-Path $pattern 'shell.rs') @'

#[cfg(test)]
pub(crate) fn dpi_review_icon(path: &Path, edge: i32, wic: &IWICImagingFactory, mode: Appearances) -> Result<Raster> {
    icon_with_appearance(path, edge, wic, mode)
}
'@
    $layer=Join-Path $pattern 'render/layered.rs'
    Inject $layer '    dc: HDC,' @'
    dc: HDC,
    #[cfg(test)]
    probe_bits: *const u8,
'@
    Inject $layer '                dc,' @'
                dc,
                #[cfg(test)]
                probe_bits: bits.cast(),
'@
    Add-Content -LiteralPath $layer @'

#[cfg(test)]
impl Layer {
    pub(super) fn dpi_review_pixels(&self) -> &[u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.probe_bits, self.size.cx as usize * self.size.cy as usize * 4)
        }
    }
}
'@
    $render=Join-Path $pattern 'render.rs'
    Inject $render '            return layered.publish(window);' @'
            #[cfg(test)]
            if window.is_invalid() {
                return Ok(());
            }
            return layered.publish(window);
'@
    Add-Content -LiteralPath $render @'

#[cfg(test)]
impl Render {
    pub(crate) fn dpi_review_pixels(&self) -> Result<&[u8]> {
        Ok(self.layered.as_ref().ok_or("test did not bind the real D2D backing")?.dpi_review_pixels())
    }
}
'@
    $oldOut=$env:DESKTOP_DPI_ICON_REVIEW_OUT
    $oldGame=$env:DESKTOP_DPI_ICON_REVIEW_GAME
    try {
        $env:DESKTOP_DPI_ICON_REVIEW_OUT=$destination
        $env:DESKTOP_DPI_ICON_REVIEW_GAME=if($Game){'1'}
        Push-Location -LiteralPath $dir
        try {
            & cargo test --locked --offline --target-dir $target -p desktop-prototypes --example self_draw_desktop dpi_icon_resolution_review -- --ignored --nocapture 2>&1 |
                Tee-Object -FilePath (Join-Path $destination 'run.log') | Out-Host
            Check 'isolated cargo test'
        } finally { Pop-Location }
    } finally {
        $env:DESKTOP_DPI_ICON_REVIEW_OUT=$oldOut
        $env:DESKTOP_DPI_ICON_REVIEW_GAME=$oldGame
    }
    if (!(Test-Path -LiteralPath (Join-Path $destination 'result.json'))) { throw 'Missing probe result' }
    $verified=Get-Content -LiteralPath (Join-Path $destination 'result.json') -Raw|ConvertFrom-Json
    if (![string]::Equals($verified.build_origin,$dir,[StringComparison]::OrdinalIgnoreCase)) {
        throw 'Cargo did not run the requested archived source.'
    }
    if ($Game -and @($verified.game).Count -ne 6) { throw 'GAME coverage did not run all six cases.' }
    $rev | Set-Content -LiteralPath (Join-Path $destination 'revision.txt')
}
if (!$CandidateOnly) { Run $Baseline baseline }
if ($Candidate) { Run $Candidate candidate }
$out
