param([switch]$Native, [switch]$Offline, [string]$ReleaseTargetDirectory = 'target')
$ErrorActionPreference = 'Stop'
$projectPath = Split-Path -Parent $PSScriptRoot
$releaseTargetPath = if ([IO.Path]::IsPathRooted($ReleaseTargetDirectory)) { $ReleaseTargetDirectory } else { Join-Path $projectPath $ReleaseTargetDirectory }
function Invoke-NativeCheck {
    param([string]$Name, [string[]]$Arguments)
    $outputPath = Join-Path $projectPath "test/output/verify-$Name.log"
    $errorPath = Join-Path $projectPath "test/output/verify-$Name-error.log"
    New-Item -ItemType Directory -Force (Split-Path -Parent $outputPath) | Out-Null
    # GUI executables can return control to PowerShell before exiting. Always
    # wait on this process and inspect its own exit code, not stale LASTEXITCODE.
    # Current test arguments are relative fixture paths without spaces.
    $process = Start-Process -FilePath (Join-Path $releaseTargetPath 'release/desktop-organizer.exe') -ArgumentList $Arguments -WindowStyle Hidden -RedirectStandardOutput $outputPath -RedirectStandardError $errorPath -Wait -PassThru
    Get-Content -LiteralPath $outputPath
    Get-Content -LiteralPath $errorPath
    if ($process.ExitCode -ne 0) { throw "$Name failed (exit $($process.ExitCode))" }
    if ((Get-Item -LiteralPath $outputPath).Length -eq 0) { throw "$Name produced no verification result" }
}
Push-Location -LiteralPath $projectPath
try {
    $cargoArguments = @('--locked')
    if ($Offline) { $cargoArguments += '--offline' }
    # This compatibility script still verifies and builds the legacy GUI.
    # The workspace's safe default now selects the new organizer instead.
    $legacyPackage = 'desktop-organizer'
    $prototypePackage = 'desktop-prototypes'
    cargo fmt -p $legacyPackage -p $prototypePackage --check
    if ($LASTEXITCODE -ne 0) { throw 'cargo fmt failed' }
    cargo check @cargoArguments -p $legacyPackage
    if ($LASTEXITCODE -ne 0) { throw 'cargo check failed' }
    cargo test @cargoArguments -p $legacyPackage -p $prototypePackage
    if ($LASTEXITCODE -ne 0) { throw 'cargo test failed' }
    cargo clippy @cargoArguments -p $legacyPackage -p $prototypePackage --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw 'cargo clippy failed' }
    cargo build @cargoArguments -p $legacyPackage --bin desktop-organizer --release --target-dir $releaseTargetPath
    if ($LASTEXITCODE -ne 0) { throw 'release build failed' }
    if ($Native) {
        # Reproduce a launcher hiding the console; explicit dialogs must still show.
        Invoke-NativeCheck -Name dialog -Arguments '--dialog-check'
        Invoke-NativeCheck -Name blank-input -Arguments '--blank-input-check'
        Invoke-NativeCheck -Name window -Arguments '--native-check'
        Invoke-NativeCheck -Name preview -Arguments '--preview-directory','test/fixtures/sample-desktop','--smoke-test','--config','test/output/verify-preview.json'
        Invoke-NativeCheck -Name icon -Arguments '--icon-check','test/fixtures/sample-desktop/计划.txt'
        Invoke-NativeCheck -Name namespace -Arguments '--shell-items-check'
        Invoke-NativeCheck -Name workspace -Arguments '--workspace-directory','test/fixtures/sample-desktop','--smoke-test','--config','test/output/verify-workspace.json'
        Invoke-NativeCheck -Name lifecycle -Arguments '--workspace-check','--config','test/output/verify-workspace.json'
        Invoke-NativeCheck -Name transfer -Arguments '--transfer-check'
        Invoke-NativeCheck -Name desktop-view -Arguments '--desktop-view-check'
        Invoke-NativeCheck -Name desktop-position -Arguments '--desktop-position-check'
        Invoke-NativeCheck -Name desktop-regions -Arguments '--desktop-regions-check'
        Invoke-NativeCheck -Name native-filter -Arguments '--native-filter-check'
        Invoke-NativeCheck -Name native-collection -Arguments '--native-collection-check'
        & (Join-Path $PSScriptRoot 'native-desktop.ps1') -Binary (Join-Path $releaseTargetPath 'release/desktop-organizer.exe') -OutputDirectory 'test/output/native-desktop-preservation'
    }
} finally { Pop-Location }
