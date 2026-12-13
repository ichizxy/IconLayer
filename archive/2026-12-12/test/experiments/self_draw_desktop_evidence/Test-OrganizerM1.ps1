#Requires -Version 7.4
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).ProviderPath
$exe = (Resolve-Path -LiteralPath $Executable).ProviderPath
$target = (Join-Path $repo 'target') + [IO.Path]::DirectorySeparatorChar
if ([IO.Path]::GetFileName($exe) -cne 'desktop-drawing.exe' -or !$exe.StartsWith($target, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Build the official candidate into a separate target directory and pass its desktop-drawing.exe.'
}
function DrawingProcesses {
    @(Get-Process -Name desktop-drawing -ErrorAction SilentlyContinue | Sort-Object Id | ForEach-Object {
        if (!$_.Path) { throw "Cannot establish the identity of desktop-drawing PID $($_.Id)." }
        [pscustomobject]@{ id = $_.Id; path = $_.Path }
    })
}
$before = @(DrawingProcesses)
if (@($before | Where-Object path -EQ $exe).Count) { throw 'The candidate is already running; do not reuse an installed instance.' }
$probeType = 'DesktopDrawingEvidence.FixtureProbe' -as [type]
if (!$probeType) {
    Add-Type -Path @((Join-Path $PSScriptRoot 'DesktopDrawingFixtureProbe.cs'), (Join-Path $PSScriptRoot 'OrganizerM1Probe.cs'))
} elseif (!$probeType.GetMethod('RunOrganizerM1')) {
    throw 'Run this script in a fresh pwsh session; an older FixtureProbe is already loaded.'
}
$nonce = [Guid]::NewGuid().ToString('N')
$base = Join-Path $repo 'test/output/self-draw-desktop'
foreach ($ancestor in @(Get-Item -LiteralPath $repo, (Join-Path $repo 'test'), (Join-Path $repo 'test/output'), $base -Force -ErrorAction SilentlyContinue)) {
    if ($ancestor.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw "Refusing to write through $($ancestor.FullName)" }
}
$output = Join-Path $base "m1-$nonce"
$fixture = Join-Path $base "m1-$nonce-fixture"
$null = New-Item -ItemType Directory -Path $output
$null = New-Item -ItemType Directory -Path $fixture
$a = Join-Path $fixture "A-$($nonce.Substring(0,8)).txt"
$b = Join-Path $fixture "B-$($nonce.Substring(0,8)).ico"
[IO.File]::WriteAllText((Join-Path $fixture '.self-draw-desktop-fixture'), 'self-draw-desktop-fixture-v1')
[IO.File]::WriteAllText($a, "Disposable organizer M1 item A: $nonce`n")
# A solid asymmetric green recording mark is distinguishable from A's document icon.
$ico = [IO.BinaryWriter]::new([IO.File]::Open($b, [IO.FileMode]::CreateNew))
try {
    $ico.Write([uint16]0); $ico.Write([uint16]1); $ico.Write([uint16]1)
    $ico.Write([byte[]]@(32,32,0,0)); $ico.Write([uint16]1); $ico.Write([uint16]32)
    $ico.Write([uint32]4264); $ico.Write([uint32]22)
    $ico.Write([uint32]40); $ico.Write([int32]32); $ico.Write([int32]64)
    $ico.Write([uint16]1); $ico.Write([uint16]32); $ico.Write([byte[]]::new(24))
    for ($y = 0; $y -lt 32; ++$y) {
        for ($x = 0; $x -lt 32; ++$x) {
            [byte[]]$pixel = if ($x -lt 12 -or $y -gt 22) { 83,215,38,255 } else { 40,168,16,255 }
            $ico.Write($pixel)
        }
    }
    $ico.Write([byte[]]::new(128))
} finally { $ico.Dispose() }

Write-Host "Evidence: $output"
$before | ConvertTo-Json -AsArray | Set-Content -LiteralPath (Join-Path $output 'resident-before.json')
try {
    [DesktopDrawingEvidence.FixtureProbe]::RunOrganizerM1($exe, $fixture, $a, $b, $output) |
        Tee-Object -FilePath (Join-Path $output 'result.json')
} finally {
    $after = @(DrawingProcesses)
    $after | ConvertTo-Json -AsArray | Set-Content -LiteralPath (Join-Path $output 'resident-after.json')
    if ((ConvertTo-Json -InputObject $before -Compress) -cne (ConvertTo-Json -InputObject $after -Compress)) {
        throw "The resident process inventory changed during the check; see $output."
    }
}
