[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$CompiledWorkspace,
    [ValidatePattern('^[a-z][a-z0-9-]+$')][string]$Label=('fixture-'+(Get-Date -Format 'yyyyMMdd-HHmmssfff'))
)
$ErrorActionPreference='Stop'
$repo=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$exe=(Resolve-Path -LiteralPath $Executable).ProviderPath
$root=(Resolve-Path -LiteralPath $CompiledWorkspace).ProviderPath
if ([IO.Path]::GetFileName($exe) -cne 'desktop-drawing.exe') { throw 'Expected the desktop drawing application, not the legacy program.' }
$output=Join-Path $repo "test/output/desktop-drawing/$Label"
if (Test-Path -LiteralPath $output) { throw "The evidence folder already exists: $output" }
$null=New-Item -ItemType Directory -Path $output
$nonce=[Guid]::NewGuid().ToString('N')
$cwd=Join-Path $env:TEMP "desktop-drawing-cwd-$nonce"
$null=New-Item -ItemType Directory -Path $cwd
$inspect=Join-Path $root "test/output/self-draw-desktop/fixture-evidence-$nonce.json"
if (!('DesktopDrawingEvidence.FixtureProbe' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'DesktopDrawingFixtureProbe.cs')
}
try {
    $preview='--preview --inspect "'+$inspect+'"'
    [DesktopDrawingEvidence.FixtureProbe]::Run(
        $exe,'DesktopOrganizer.DesktopDrawing.Preview.v1',$preview,$cwd,$inspect,$output
    ) | Tee-Object -FilePath (Join-Path $output 'result.json')
} finally {
    if (Test-Path -LiteralPath $inspect) {
        Copy-Item -LiteralPath $inspect -Destination (Join-Path $output 'last-inspect.json')
        Remove-Item -LiteralPath $inspect
    }
    # The application working directory is deliberately outside the checkout.
    Remove-Item -LiteralPath $cwd
}
