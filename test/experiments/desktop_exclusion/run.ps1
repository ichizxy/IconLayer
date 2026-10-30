param(
    [ValidateSet('Debug', 'Release', 'Both')]
    [string]$Configuration = 'Both',
    [ValidateRange(30, 300)]
    [int]$TimeoutSeconds = 90
)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
$logs = Join-Path $repo "test/output/desktop-exclusion-run-$stamp"
New-Item -ItemType Directory -Path $logs | Out-Null
Push-Location $repo
try {
    $os = Get-ItemProperty 'HKLM:/SOFTWARE/Microsoft/Windows NT/CurrentVersion'
    [ordered]@{
        build = $os.CurrentBuildNumber
        ubr = $os.UBR
        displayVersion = $os.DisplayVersion
        architecture = $env:PROCESSOR_ARCHITECTURE
        utc = [DateTime]::UtcNow.ToString('o')
    } | ConvertTo-Json | Set-Content (Join-Path $logs 'environment.json') -Encoding utf8
    & cargo fmt --all -- --check *> (Join-Path $logs 'fmt.log')
    if ($LASTEXITCODE -ne 0) { throw 'cargo fmt failed' }
    & cargo clippy --example desktop_exclusion_probe -- -D warnings *> (Join-Path $logs 'clippy.log')
    if ($LASTEXITCODE -ne 0) { throw 'cargo clippy failed' }
    $modes = if ($Configuration -eq 'Both') { @('Debug', 'Release') } else { @($Configuration) }
    $results = @()
    foreach ($mode in $modes) {
        $cargoArgs = @('build', '--example', 'desktop_exclusion_probe')
        if ($mode -eq 'Release') { $cargoArgs += '--release' }
        & cargo @cargoArgs *> (Join-Path $logs "$mode-build.log")
        if ($LASTEXITCODE -ne 0) { throw "$mode build failed" }
        $binary = Join-Path $repo "target/$($mode.ToLower())/examples/desktop_exclusion_probe.exe"
        $stdout = Join-Path $logs "$mode-stdout.log"
        $stderr = Join-Path $logs "$mode-stderr.log"
        $process = Start-Process -FilePath $binary -WorkingDirectory $repo -WindowStyle Hidden -PassThru -RedirectStandardOutput $stdout -RedirectStandardError $stderr
        if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
            # Only the disposable process just started here; never Explorer or the app.
            Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
            throw "$mode probe exceeded timeout; logs: $logs"
        }
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw "$mode probe failed; inspect $stderr and $stdout" }
        $resultPath = (Get-Content $stdout | Select-Object -Last 1).Trim()
        $result = Get-Content -Raw -LiteralPath $resultPath | ConvertFrom-Json
        if (-not $result.harness_completed) { throw "$mode harness incomplete: $resultPath" }
        $results += [ordered]@{
            mode = $mode
            result = $resultPath
            sha256 = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash
            realDesktopUnchanged = $result.real_desktop_unchanged
            resourceCounts = $result.gdi_user_after_each_round
        }
        Write-Output "$mode evidence: $resultPath"
    }
    $results | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $logs 'runs.json') -Encoding utf8
    Write-Output "Run logs: $logs"
} finally {
    Pop-Location
}
