param([switch]$Check)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
Push-Location $repo
try {
    & cargo build --example desktop_exclusion_probe
    if ($LASTEXITCODE -ne 0) { throw 'Live desktop experiment build failed' }
    $logs = Join-Path $repo ('test/output/live-launch-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    New-Item -ItemType Directory -Path $logs | Out-Null
    $mode = if ($Check) { '--live-desktop-check' } else { '--live-desktop' }
    $process = Start-Process -FilePath (Join-Path $repo 'target/debug/examples/desktop_exclusion_probe.exe') -ArgumentList $mode -WorkingDirectory $repo -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $logs 'stdout.log') -RedirectStandardError (Join-Path $logs 'stderr.log')
    if ($Check) {
        if (-not $process.WaitForExit(90000)) {
            $process.Kill()
            throw "Live check timed out; cleanup watchdog will remove unchanged fixture shortcuts. Logs: $logs"
        }
        if ($process.ExitCode -ne 0) { throw "Live check failed. Logs: $logs" }
    }
    [ordered]@{ pid = $process.Id; logs = $logs; mode = $mode; autoCloseSeconds = 600 } | ConvertTo-Json
} finally { Pop-Location }
