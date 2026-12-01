[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$CompiledWorkspace,
    [ValidatePattern('^[a-z][a-z0-9-]+$')][string]$Label=('fixture-'+(Get-Date -Format 'yyyyMMdd-HHmmssfff')),
    [ValidatePattern('^[a-z][a-z0-9-]+$')][string]$Group,
    [switch]$NativeFixtureMenu
)
$ErrorActionPreference='Stop'
$repo=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$exe=(Resolve-Path -LiteralPath $Executable).ProviderPath
$root=(Resolve-Path -LiteralPath $CompiledWorkspace).ProviderPath
if ([IO.Path]::GetFileName($exe) -cne 'desktop-drawing.exe') { throw 'Expected the desktop drawing application, not the legacy program.' }
$parent=Join-Path $repo 'test/output/desktop-drawing'
if ($Group) { $parent=Join-Path $parent $Group }
$output=Join-Path $parent $Label
if (Test-Path -LiteralPath $output) { throw "The evidence folder already exists: $output" }
$null=New-Item -ItemType Directory -Path $output
if (!('DesktopDrawingEvidence.FixtureProbe' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'DesktopDrawingFixtureProbe.cs')
}
$originalTmp=$env:TMP
$originalTemp=$env:TEMP
$nonce=[Guid]::NewGuid().ToString('N')
$cwd=Join-Path $originalTemp "desktop-drawing-cwd-$nonce"
$null=New-Item -ItemType Directory -Path $cwd
$inspect=Join-Path $root "test/output/self-draw-desktop/fixture-evidence-$nonce.json"
$fixtureTemp=Join-Path $cwd 'sample-temp'
try {
    $preview='--preview --inspect "'+$inspect+'"'
    $nativeFixtureTemp=$null
    # Only this process and the child inherit this new empty TEMP root.
    $null=[IO.Directory]::CreateDirectory($fixtureTemp)
    $env:TEMP=$fixtureTemp
    $env:TMP=$fixtureTemp
    if ($NativeFixtureMenu) {
        $preview+=' --native-fixture-menu'
        $nativeFixtureTemp=$fixtureTemp
    }
    [DesktopDrawingEvidence.FixtureProbe]::Run(
        $exe,'DesktopOrganizer.DesktopDrawing.Preview.v1',$preview,$cwd,$inspect,$output,$nativeFixtureTemp
    ) | Tee-Object -FilePath (Join-Path $output 'result.json')
} finally {
    $env:TMP=$originalTmp
    $env:TEMP=$originalTemp
    if (Test-Path -LiteralPath $inspect) {
        Copy-Item -LiteralPath $inspect -Destination (Join-Path $output 'last-inspect.json')
        Remove-Item -LiteralPath $inspect
    }
    # The application working directory is deliberately outside the checkout.
    # Clean only products of this run, refuse unexpected children/reparse paths.
    if (Test-Path -LiteralPath $fixtureTemp) {
        $tempInfo=Get-Item -LiteralPath $fixtureTemp -Force
        if (!$tempInfo.PSIsContainer -or $tempInfo.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw 'Fixture TEMP identity changed' }
        $rows=@(Get-ChildItem -LiteralPath $fixtureTemp -Force)
        if ($rows.Count -gt 1) { throw 'Privacy guard: unexpected fixture TEMP entries' }
        if ($rows.Count -eq 1) {
            $fixture=$rows[0]
            if (!$fixture.PSIsContainer -or $fixture.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) -or
                $fixture.Name -cnotmatch '^desktop-drawing-[0-9]+-[0-9]+$' -or $fixture.Parent.FullName -cne $tempInfo.FullName) {
                throw 'Fixture directory identity changed'
            }
            $expected=@('.self-draw-desktop-fixture','01 计划.txt','01 计划-验收.txt','02 资料','03 备忘.txt','04 图标.ico','05 项目清单.txt')
            $children=@(Get-ChildItem -LiteralPath $fixture.FullName -Force)
            foreach ($entry in $children) {
                if ($entry.Name -cnotin $expected -or $entry.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) -or
                    ($entry.PSIsContainer -ne ($entry.Name -ceq '02 资料')) -or
                    ($entry.PSIsContainer -and @(Get-ChildItem -LiteralPath $entry.FullName -Force).Count -gt 0)) {
                    throw 'Privacy guard: unexpected child in the disposable fixture'
                }
            }
            foreach ($entry in $children) { Remove-Item -LiteralPath $entry.FullName -Force }
            Remove-Item -LiteralPath $fixture.FullName
        }
        Remove-Item -LiteralPath $tempInfo.FullName
    }
    Remove-Item -LiteralPath $cwd
}
