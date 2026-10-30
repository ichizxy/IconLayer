$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
Push-Location $repo
try {
    & cargo build --example desktop_exclusion_probe
    if ($LASTEXITCODE -ne 0) { throw 'Preview build failed' }
    $logs = Join-Path $repo ('test/output/native-fence-launch-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    New-Item -ItemType Directory -Path $logs | Out-Null
    $process = Start-Process -FilePath (Join-Path $repo 'target/debug/examples/desktop_exclusion_probe.exe') -ArgumentList '--preview' -WorkingDirectory $repo -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $logs 'stdout.log') -RedirectStandardError (Join-Path $logs 'stderr.log')
    [ordered]@{ pid = $process.Id; logs = $logs; mode = 'visible native Shell fixture'; autoCloseSeconds = 600 } | ConvertTo-Json
} finally { Pop-Location }
