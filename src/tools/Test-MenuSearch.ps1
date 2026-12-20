#requires -Version 5.1
# pwsh -NoProfile -NonInteractive -File src/tools/Test-MenuSearch.ps1 -Run
[CmdletBinding(PositionalBinding=$false)]
param([switch] $Run)
if (!$Run) { Write-Output 'search=skipped requires=-Run'; return }
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 1.0

function Confirm-SearchProvider([string] $provider) {
    if (![Environment]::Is64BitProcess) { throw 'requires_64_bit' }
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($provider)
    if ($info.FileVersion -cne '1.4.1.1032' -or $info.CompanyName -cne 'voidtools') {
        throw 'unreviewed_version'
    }
    # Exact localized subkey, independent of console/script code page.
    $verb = [string][char]0x641c + [char]0x7d22 + ' everything...'
    foreach ($class in 'Folder','Directory\Background') {
        $path = "$class\shell\$verb"
        $token = if ($class -eq 'Folder') { '%1' } else { '%V' }
        $expected = '"{0}" -path "{1}"' -f $provider, $token
        $override = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Classes\$path")
        if ($override) { $override.Dispose(); throw 'user_override' }
        foreach ($key in @(
            [Microsoft.Win32.Registry]::ClassesRoot.OpenSubKey("$path\command")
            [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey("Software\Classes\$path\command")
        )) {
            if (!$key) { throw 'missing_template' }
            try {
                if ($key.GetValueKind('') -ne 'String' -or $key.GetValue('') -cne $expected -or
                    $key.GetValueNames() -contains 'DelegateExecute') { throw 'unexpected_template' }
            } finally { $key.Dispose() }
        }
    }
}

$failure = 'runner'
try {
    . "$PSScriptRoot\MenuTestJob.ps1"
    $failure = 'workspace'
    $project = [IO.Path]::GetFullPath("$PSScriptRoot\..\..")
    $target = "$project\target"
    Assert-RegularPath $project $true
    if (![IO.Directory]::Exists($target)) { $null = New-Item -ItemType Directory -Path $target }
    Assert-RegularPath $target $true
    $failure = 'build_or_binary'
    Push-Location -LiteralPath $project
    try { $exe = Get-TestBinary $target } finally { Pop-Location }
    $failure = 'job_setup'
    $id = [guid]::NewGuid().ToString('N')
    $root = "$target\menu-search-$id"
    $cwd = "$root\cwd"
    $null = New-Item -ItemType Directory -Path $root
    $null = New-Item -ItemType Directory -Path $cwd
    Assert-RegularPath $cwd $true
    Initialize-ArchiveJob $cwd

    $failure = 'provider'
    $provider = 'C:\Program Files\Everything\Everything.exe'
    Assert-RegularPath $provider $false
    $pin = [IO.File]::OpenRead($provider)
    try {
        Confirm-SearchProvider $provider
        $copy = "$cwd\Everything.exe"
        [IO.File]::Copy($provider, $copy, $false)
    } finally { $pin.Dispose() }
    $failure = 'job_launch_or_cleanup'
    $option = '--ignored --exact menu::catalog::tests::shellcheck::search_git::client::private_search_client --nocapture --test-threads=1'
    $previous = $env:ICONLAYER_TEST_SEARCH
    $lease = [IO.File]::OpenRead($copy)
    try {
        $env:ICONLAYER_TEST_SEARCH = $id
        $job = [IconLayerJob]::new($exe, $option, $root, 40000)
    } finally {
        $env:ICONLAYER_TEST_SEARCH = $previous
        $lease.Dispose()
        [IO.File]::Delete($copy)
    }
    $failure = 'evidence'
    foreach ($stage in [regex]::Matches($job.Output, '(?m)^search_stage=(fixture|launch|window|controls|unreadable|truncated|query|total|files|total_verified|files_verified|set_failed|list_unreadable|close|verified)\r?$')) {
        Write-Output $stage.Value.Trim()
    }
    Write-Output "active=$($job.ActiveAtExit) exit=$($job.ExitCode)"
    if ($job.Timeout -or $job.ExitCode -eq 124) { $failure = 'timeout'; throw $failure }
    if ($job.ActiveAtExit -or $job.ExitCode) { $failure = 'test_failed'; throw $failure }
    if ([regex]::Matches($job.Output, '(?m)^search_stage=verified\r?$').Count -ne 3) { throw $failure }
    Write-Output 'search=passed all=3 folder=2 background=1 shell_dispatch=0'
} catch {
    Write-Output "search=failed reason=$failure"
    exit 1
}
