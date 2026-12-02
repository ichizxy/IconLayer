#Requires -Version 7.4
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Executable,[switch]$PinOnly)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).ProviderPath
$candidate = (Get-Item -LiteralPath $Executable)
$expected = Join-Path $repo 'target/desktop-drawing-box-layers/release/desktop-drawing.exe'
if ($candidate.FullName -ne $expected -or $candidate.PSIsContainer -or ($candidate.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Use the separately frozen Box Layers Release; never use a resident executable.'
}
function Inventory {
    @(Get-Process -Name desktop-drawing -ErrorAction SilentlyContinue | Sort-Object Id | ForEach-Object {
        if (!$_.Path) { throw 'Unable to verify desktop-drawing process identity' }
        [pscustomobject]@{ id = $_.Id; path = $_.Path }
    })
}
$resident = @(Inventory)
if (@($resident | Where-Object path -eq $candidate.FullName).Count) { throw 'The designated candidate is already running' }

$sources = @('DesktopDrawingFixtureProbe.cs','OrganizerM1Probe.cs','OrganizerM2ArtworkProbe.cs','OrganizerM3DockProbe.cs','OrganizerM4VisibilityProbe.cs','OrganizerBoxLayersProbe.cs') |
    ForEach-Object { Join-Path $PSScriptRoot $_ }
Add-Type -Path $sources
$base = Join-Path $repo 'test/output/self-draw-desktop'
for ($dir = [IO.DirectoryInfo]::new($base); $dir; $dir = $dir.Parent) {
    if ($dir.Exists -and ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Evidence root has a reparse point' }
}
$nonce=[Guid]::NewGuid().ToString('N')
$output=Join-Path $base "box-layers-release-$nonce"
$fixture=Join-Path $base "box-layers-release-$nonce-fixture"
$null=New-Item -ItemType Directory -Path $output,$fixture
$a=Join-Path $fixture 'A-upper.ico'
$b=Join-Path $fixture 'B-lower.ico'
[IO.File]::WriteAllText((Join-Path $fixture '.self-draw-desktop-fixture'),'self-draw-desktop-fixture-v1')
function Write-FillIcon([string]$path,[uint32]$left,[uint32]$right) {
    $w=[IO.BinaryWriter]::new([IO.File]::Open($path,[IO.FileMode]::CreateNew))
    try {
        $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]1)
        $w.Write([byte[]]@(32,32,0,0)); $w.Write([uint16]1); $w.Write([uint16]32)
        $w.Write([uint32]4264); $w.Write([uint32]22)
        $w.Write([uint32]40); $w.Write([int32]32); $w.Write([int32]64)
        $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([byte[]]::new(24))
        for($y=0;$y-lt 32;$y++) { for($x=0;$x-lt 32;$x++) { if($x-lt 11){$w.Write($left)}else{$w.Write($right)} } }
        $w.Write([byte[]]::new(128))
    } finally { $w.Dispose() }
}
Write-FillIcon $a 0xffff0078u 0xffff4031u
Write-FillIcon $b 0xff24eae0u 0xff4776f0u
Write-Host "Evidence: $output"
@{path=$candidate.FullName;bytes=$candidate.Length;write_utc=$candidate.LastWriteTimeUtc} |
    ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'version.json') -Encoding utf8
try {
    $result = [DesktopDrawingEvidence.FixtureProbe]::RunOrganizerBoxLayers($candidate.FullName,$fixture,$a,$b,$output,$PinOnly.IsPresent)
    $result | Tee-Object -FilePath (Join-Path $output 'result.json')
    if (!($result | ConvertFrom-Json).padding_route_correct) { throw 'The visible lower icon under upper padding routed to the wrong source.' }
} catch {
    $_.Exception.ToString() | Set-Content -LiteralPath (Join-Path $output 'failure.txt') -Encoding utf8
    throw
} finally {
    $after=@(Inventory)
    if ((ConvertTo-Json -InputObject $resident -Compress) -cne (ConvertTo-Json -InputObject $after -Compress)) {
        throw "Process inventory changed or private candidate did not exit; see $output"
    }
}
