#requires -Version 5.1
<#
.SYNOPSIS
Opt in to six real 7-Zip Shell round trips on disposable project samples.
.EXAMPLE
pwsh -NoProfile -NonInteractive -File src/tools/Test-MenuArchive.ps1 -Run
#>
[CmdletBinding(PositionalBinding=$false)]
param([switch] $Run)

if (!$Run) { Write-Output 'archive=skipped requires=-Run'; return }
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 1.0

function Assert-RegularPath([string] $path, [bool] $directory) {
    if ($path -notmatch '^[A-Za-z]:\\' -or [IO.Path]::GetFullPath($path) -ne $path) {
        throw 'invalid_path'
    }
    while ($path) {
        $attributes = [IO.File]::GetAttributes($path)
        if (($attributes -band [IO.FileAttributes]::ReparsePoint) -or
            [bool]($attributes -band [IO.FileAttributes]::Directory) -ne $directory) {
            throw 'unexpected_file_type'
        }
        $directory = $true
        $path = [IO.Path]::GetDirectoryName($path)
    }
}

function Confirm-Provider {
    if (![Environment]::Is64BitProcess) { throw 'requires_64_bit' }
    $class = 'CLSID\{23170F69-40C1-278A-1000-000100020000}'
    $override = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Classes\$class")
    if ($null -ne $override) { $override.Dispose(); throw 'user_override' }
    $key = "$class\InprocServer32"
    $dll = [Microsoft.Win32.Registry]::GetValue("HKEY_CLASSES_ROOT\$key", '', $null)
    $machine = [Microsoft.Win32.Registry]::GetValue("HKEY_LOCAL_MACHINE\Software\Classes\$key", '', $null)
    if ($dll -isnot [string] -or $machine -isnot [string] -or $dll -ne $machine -or
        [IO.Path]::GetFileName($dll) -ne '7-zip.dll') { throw 'unexpected_provider' }
    $gui = [IO.Path]::Combine([IO.Path]::GetDirectoryName($dll), '7zG.exe')
    foreach ($file in @($dll, $gui)) {
        Assert-RegularPath $file $false
        if ([Diagnostics.FileVersionInfo]::GetVersionInfo($file).FileVersion -ne '26.03') {
            throw 'unreviewed_version'
        }
    }
}

function Get-TestBinary($target) {
    $lines = & cargo.exe test --no-run --message-format=json --manifest-path src/Cargo.toml --target-dir target --locked --offline -p icon-layer --bin icon-layer 2>$null
    if ($LASTEXITCODE -ne 0) { throw 'build_failed' }
    $candidates = @(foreach ($line in $lines) {
        if ($line -notmatch '"compiler-artifact"') { continue }
        $artifact = ConvertFrom-Json -InputObject $line
        if ($artifact.reason -ceq 'compiler-artifact' -and $artifact.profile.test -and
            $artifact.target.name -ceq 'icon-layer' -and $artifact.target.kind -ccontains 'bin') {
            $artifact.executable
        }
    })
    if ($candidates.Count -ne 1) { throw 'ambiguous_binary' }
    $exe = $candidates[0]
    if ([IO.Path]::GetDirectoryName($exe) -ne "$target\debug\deps" -or
        [IO.Path]::GetFileName($exe) -cnotmatch '^icon_layer-[0-9a-f]+\.exe$') {
        throw 'unexpected_binary'
    }
    Assert-RegularPath $exe $false
    return $exe
}

function Initialize-ArchiveJob($cwd) {
    # Import only the existing job factory; the portable runner has its own entry point.
    $source = [IO.File]::ReadAllText("$PSScriptRoot\Test-IconLayer.ps1")
    $tokens = $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseInput($source, [ref]$tokens, [ref]$errors)
    $definitions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
            $node.Name -ceq 'Initialize-JobRunner'
    }, $false))
    if ($errors.Count -or $definitions.Count -ne 1) { throw 'missing_job_factory' }
    $tempDir = $cwd
    . ($definitions[0].Body.GetScriptBlock())
}

$failure = 'workspace'
try {
    $project = [IO.Path]::GetFullPath("$PSScriptRoot\..\..")
    $target = "$project\target"
    Assert-RegularPath $project $true
    if (![IO.Directory]::Exists($target)) { $null = New-Item -ItemType Directory -Path $target }
    Assert-RegularPath $target $true
    $failure = 'build_or_binary'
    Push-Location -LiteralPath $project
    try { $exe = Get-TestBinary $target } finally { Pop-Location }

    $failure = 'job_setup'
    $root = Join-Path $target ('menu-archive-' + [guid]::NewGuid().ToString('N'))
    $cwd = Join-Path $root 'cwd'
    $null = New-Item -ItemType Directory -Path $root
    $null = New-Item -ItemType Directory -Path $cwd
    Assert-RegularPath $cwd $true
    Initialize-ArchiveJob $cwd
    $failure = 'provider'
    Confirm-Provider

    $failure = 'job_launch_or_cleanup'
    $option = '--ignored --exact menu::catalog::tests::shellcheck::installed::roundtrip::private_zip_roundtrip --nocapture --test-threads=1'
    $previous = $env:ICONLAYER_TEST_7ZIP_ROUNDTRIP
    try {
        $env:ICONLAYER_TEST_7ZIP_ROUNDTRIP = '1'
        $job = [IconLayerJob]::new($exe, $option, $root, 40000)
    } finally {
        $env:ICONLAYER_TEST_7ZIP_ROUNDTRIP = $previous
    }
    $failure = 'evidence'
    $rounds = [regex]::Matches($job.Output, '(?m)^zip_verified=1 extracted_verified=1\r?$').Count
    $dispatches = [regex]::Matches($job.Output, '(?m)^shell_dispatch=1\r?$').Count
    $popupSelections = [regex]::Matches($job.Output, '(?m)^popup_selection_verified=1\r?$').Count
    Write-Output "rounds=$rounds dispatches=$dispatches popup_selections=$popupSelections active=$($job.ActiveAtExit) exit=$($job.ExitCode)"
    if ($job.Timeout -or $job.ExitCode -eq 124) { $failure = 'timeout'; throw $failure }
    if ($job.ActiveAtExit) { $failure = 'active_processes'; throw $failure }
    if ($job.ExitCode) { $failure = 'test_failed'; throw $failure }
    if ($rounds -ne 6 -or $dispatches -ne 12 -or $popupSelections -ne 12) { throw $failure }
    Write-Output 'archive=passed'
} catch {
    Write-Output "archive=failed reason=$failure"
    exit 1
}
