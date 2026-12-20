#requires -Version 5.1
<#
.SYNOPSIS
Opt in to six real 7-Zip Shell round trips on disposable project samples.
.EXAMPLE
pwsh -NoProfile -NonInteractive -File src/tools/Test-MenuArchive.ps1 -Run
.EXAMPLE
pwsh -NoProfile -NonInteractive -File src/tools/Test-MenuArchive.ps1 -Run -Aggregate
.EXAMPLE
pwsh -NoProfile -NonInteractive -File src/tools/Test-MenuArchive.ps1 -Preflight
#>
[CmdletBinding(PositionalBinding=$false)]
param([switch] $Run, [switch] $Aggregate, [switch] $Preflight)

if ($Preflight -and $Run) { Write-Output 'archive=failed reason=conflicting_modes'; exit 1 }
if (!$Run -and !$Preflight) { Write-Output 'archive=skipped requires=-Run'; return }
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 1.0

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

$failure = 'workspace'
try {
    . "$PSScriptRoot\MenuTestJob.ps1"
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
    $test = if ($Preflight) { 'private_joint_preflight' }
            elseif ($Aggregate) { 'private_aggregate_zip_roundtrip' } else { 'private_zip_roundtrip' }
    $option = "--ignored --exact menu::catalog::tests::shellcheck::installed::roundtrip::$test --nocapture --test-threads=1"
    $previous = $env:ICONLAYER_TEST_7ZIP_ROUNDTRIP
    $previousAggregate = $env:ICONLAYER_TEST_7ZIP_AGGREGATE
    $previousPreflight = $env:ICONLAYER_TEST_7ZIP_PREFLIGHT
    try {
        if ($Preflight) {
            $env:ICONLAYER_TEST_7ZIP_ROUNDTRIP = $null
            $env:ICONLAYER_TEST_7ZIP_AGGREGATE = $null
            $env:ICONLAYER_TEST_7ZIP_PREFLIGHT = '1'
        } else {
            $env:ICONLAYER_TEST_7ZIP_ROUNDTRIP = '1'
            if ($Aggregate) { $env:ICONLAYER_TEST_7ZIP_AGGREGATE = '1' }
        }
        $job = [IconLayerJob]::new($exe, $option, $root, 40000)
    } finally {
        $env:ICONLAYER_TEST_7ZIP_ROUNDTRIP = $previous
        $env:ICONLAYER_TEST_7ZIP_AGGREGATE = $previousAggregate
        $env:ICONLAYER_TEST_7ZIP_PREFLIGHT = $previousPreflight
    }
    $failure = 'evidence'
    $rounds = [regex]::Matches($job.Output, '(?m)^zip_verified=1 extracted_verified=1\r?$').Count
    $dispatches = [regex]::Matches($job.Output, '(?m)^shell_dispatch=1\r?$').Count
    $popupSelections = [regex]::Matches($job.Output, '(?m)^popup_selection_verified=1\r?$').Count
    Write-Output "rounds=$rounds dispatches=$dispatches popup_selections=$popupSelections active=$($job.ActiveAtExit) exit=$($job.ExitCode)"
    if ($Aggregate -or $Preflight) {
        $verified = [regex]::Matches($job.Output, '(?m)^aggregate_branch_verified=1 peer_present=1\r?$').Count
        $stages = [regex]::Matches($job.Output, '(?m)^joint_stage=(reference|query|branch|selection|popup|dispatch)\r?$')
        $last = if ($stages.Count) { $stages[$stages.Count - 1].Groups[1].Value } else { 'start' }
        Write-Output "aggregate_verified=$verified last_stage=$last"
        $huorong = [regex]::Matches($job.Output, '(?m)^peer_entrance=huorong peer_invoked=0\r?$').Count
        $everything = [regex]::Matches($job.Output, '(?m)^peer_entrance=everything peer_invoked=0\r?$').Count
        Write-Output "entrance_only_huorong=$huorong entrance_only_everything=$everything"
        $blocked = [regex]::Match($job.Output, '(?m)^joint_blocked=(peer_projection|peer_missing|target_tree|target_missing|target_invalid|target_range|target_offset|reference_missing|reference_invalid|reference_parent|reference_sibling|aggregate_parent|aggregate_invalid|sequence)\r?$')
        if ($blocked.Success) { Write-Output "blocked=$($blocked.Groups[1].Value)" }
        if (!$Preflight) {
            $loaded = [regex]::Matches($job.Output, '(?m)^shell_dll_loaded=true\r?$').Count
            $absent = [regex]::Matches($job.Output, '(?m)^shell_dll_loaded=false\r?$').Count
            Write-Output "shell_dll_loaded=$loaded shell_dll_not_observed=$absent takeover=unconfirmed"
        }
    }
    if ($job.Timeout -or $job.ExitCode -eq 124) { $failure = 'timeout'; throw $failure }
    if ($job.ActiveAtExit) { $failure = 'active_processes'; throw $failure }
    if ($job.ExitCode) { $failure = 'test_failed'; throw $failure }
    if ($Preflight) {
        $checks = [regex]::Matches($job.Output, '(?m)^joint_preflight=1 invoked=0\r?$').Count
        if ($checks -ne 12 -or ($huorong + $everything) -ne 12 -or
            $verified -or $rounds -or $dispatches -or $popupSelections) { throw $failure }
        Write-Output 'archive_preflight=passed checks=12 invoked=0'
        return
    }
    if ($Aggregate -and ($verified -ne 12 -or ($huorong + $everything) -ne 12 -or
        ($loaded + $absent) -ne 12)) { throw $failure }
    if ($rounds -ne 6 -or $dispatches -ne 12 -or $popupSelections -ne 12) { throw $failure }
    Write-Output 'archive=passed'
} catch {
    Write-Output "archive=failed reason=$failure"
    exit 1
}
