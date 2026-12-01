#Requires -Version 7.4
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Executable)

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
$before = @(Read-DrawingProcesses)
if (@($before | Where-Object path -EQ $exe).Count) { throw 'Do not reuse the installed/running instance.' }
$probe = 'DesktopDrawingEvidence.FixtureProbe' -as [type]
if (!$probe) {
    Add-Type -Path @('DesktopDrawingFixtureProbe.cs','OrganizerM1Probe.cs','OrganizerM2ArtworkProbe.cs','OrganizerM3DockProbe.cs' | ForEach-Object { Join-Path $PSScriptRoot $_ })
} elseif (!$probe.GetMethod('RunOrganizerM3Dock')) {
    throw 'Run in a fresh pwsh process; an older FixtureProbe is loaded.'
}
$base = Join-Path $repo 'test/output/self-draw-desktop'
foreach ($ancestor in @(Get-Item -LiteralPath $repo, (Join-Path $repo 'test'), (Join-Path $repo 'test/output'), $base -Force -ErrorAction SilentlyContinue)) {
    if ($ancestor.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw "Refusing to write through $($ancestor.FullName)" }
}
$nonce = [Guid]::NewGuid().ToString('N')
$output = Join-Path $base "m3-dock-$nonce"
$fixture = Join-Path $base "m3-dock-$nonce-fixture"
$null = New-Item -ItemType Directory -Path $output
$null = New-Item -ItemType Directory -Path $fixture
Write-Host "Evidence: $output"
try {
    [DesktopDrawingEvidence.FixtureProbe]::RunOrganizerM3Dock($exe, $fixture, $output) |
        Tee-Object -FilePath (Join-Path $output 'result.json')
} finally {
    $after = @(Read-DrawingProcesses)
    if ((ConvertTo-Json -InputObject $before -Compress) -cne (ConvertTo-Json -InputObject $after -Compress)) {
        throw "The resident desktop-drawing processes changed during the check; see $output."
    }
}
