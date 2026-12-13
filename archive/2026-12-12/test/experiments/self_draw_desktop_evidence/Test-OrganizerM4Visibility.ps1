#Requires -Version 7.4
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$M3Evidence
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).ProviderPath
$exe = (Resolve-Path -LiteralPath $Executable).ProviderPath
$target = (Join-Path $repo 'target') + [IO.Path]::DirectorySeparatorChar
if ([IO.Path]::GetFileName($exe) -cne 'desktop-drawing.exe' -or !$exe.StartsWith($target, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Pass a separate official desktop-drawing.exe built from this checkout.'
}
function Read-DrawingProcesses {
    @(Get-Process -Name desktop-drawing -ErrorAction SilentlyContinue | Sort-Object Id | ForEach-Object {
        if (!$_.Path) { throw "Cannot establish the identity of desktop-drawing PID $($_.Id)." }
        [pscustomobject]@{ id = $_.Id; path = $_.Path }
    })
}
function Require-Ordinary($path, $directory) {
    $node = Get-Item -LiteralPath $path -Force
    if ($node.PSIsContainer -ne $directory -or $node.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected path type or reparse point: $path"
    }
    $node
}
$before = @(Read-DrawingProcesses)
if (@($before | Where-Object path -EQ $exe).Count) { throw 'Do not reuse the installed/running instance.' }
$probe = 'DesktopDrawingEvidence.FixtureProbe' -as [type]
if (!$probe) {
    Add-Type -Path @('DesktopDrawingFixtureProbe.cs','OrganizerM1Probe.cs','OrganizerM2ArtworkProbe.cs','OrganizerM3DockProbe.cs','OrganizerM4VisibilityProbe.cs' | ForEach-Object { Join-Path $PSScriptRoot $_ })
} elseif (!$probe.GetMethod('RunOrganizerM4Visibility')) {
    throw 'Run in a fresh pwsh process; an older FixtureProbe is loaded.'
}

$base = Join-Path $repo 'test/output/self-draw-desktop'
foreach ($ancestor in @($repo, (Join-Path $repo 'test'), (Join-Path $repo 'test/output'), $base)) {
    $null = Require-Ordinary $ancestor $true
}
$record = (Resolve-Path -LiteralPath $M3Evidence).ProviderPath
$previous = Split-Path -Parent $record
if ((Split-Path -Parent $previous) -cne $base -or (Split-Path -Leaf $previous) -cnotmatch '^m3-dock-[a-f0-9]{32}$' -or (Split-Path -Leaf $record) -cne 'result.json') {
    throw 'M3Evidence must be a successful Test-OrganizerM3Dock.ps1 result in this checkout.'
}
$null = Require-Ordinary $previous $true
$null = Require-Ordinary $record $false
$m3 = Get-Content -LiteralPath $record -Raw | ConvertFrom-Json
$fixture = "$previous-fixture"
$null = Require-Ordinary $fixture $true
if (!$m3.ui_convert_both_ways -or $m3.fixture -cne $fixture -or $m3.untouched_blank_point_client.Count -ne 2) { throw 'The M3 fixture did not reach a trusted checkpoint.' }
$fixtures = '.self-draw-desktop-fixture','A-owner.txt','B-other-box.txt','C-loose.txt','sample-artwork.bmp'
foreach ($name in $fixtures) { $null = Require-Ordinary (Join-Path $fixture $name) $false }
if (@(Get-ChildItem -LiteralPath $fixture -Force).Count -ne $fixtures.Count) { throw 'Do not run this test with unexpected fixture files.' }

$out = Join-Path $base ('m4-visibility-' + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $out
$oldLayout = (Require-Ordinary (Join-Path $previous 'layout.json') $false).FullName
Copy-Item -LiteralPath $oldLayout -Destination (Join-Path $out 'layout.json')
$icons = (Get-Content -LiteralPath $oldLayout -Raw | ConvertFrom-Json -AsHashtable).layout.icons
if ($icons.Count -gt 0) {
    $oldAssets = (Require-Ordinary (Join-Path $previous 'layout.icons') $true).FullName
    $newAssets = Join-Path $out 'layout.icons'
    $null = New-Item -ItemType Directory -Path $newAssets
    foreach ($token in ($icons.Values | Sort-Object -Unique)) {
        if ($token -cnotmatch '^art-[a-f0-9]{28}-[0-9]+\.(bmp|ico|jpg|jpeg|png)$') { throw 'Unexpected artwork path in the M3 checkpoint.' }
        $copy = (Require-Ordinary (Join-Path $oldAssets $token) $false).FullName
        # Only the managed image is needed; its issuance receipt must not be recopied.
        Copy-Item -LiteralPath $copy -Destination (Join-Path $newAssets $token)
    }
}

Write-Host "Evidence: $out"
try {
    [DesktopDrawingEvidence.FixtureProbe]::RunOrganizerM4Visibility($exe, $fixture, $out, [long]$m3.container,
        [long]$m3.other_box, [int[]]$m3.untouched_blank_point_client) | Tee-Object -FilePath (Join-Path $out 'result.json')
} finally {
    $after = @(Read-DrawingProcesses)
    if ((ConvertTo-Json -InputObject $before -Compress) -cne (ConvertTo-Json -InputObject $after -Compress)) {
        throw "The resident desktop-drawing processes changed during the check; see $out."
    }
}
