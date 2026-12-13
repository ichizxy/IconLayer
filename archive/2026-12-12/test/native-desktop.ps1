param([string]$Binary = 'target/release/desktop-organizer.exe', [string]$OutputDirectory = 'test/output/native-desktop')
$ErrorActionPreference = 'Stop'
$projectPath = Split-Path -Parent $PSScriptRoot
$binaryPath = [IO.Path]::GetFullPath($Binary, $projectPath)
$outputPath = [IO.Path]::GetFullPath($OutputDirectory, $projectPath)
if (@(Get-Process -Name desktop-organizer -ErrorAction SilentlyContinue).Count -ne 0) {
    throw '先正常退出本程序，再运行原生桌面保留检查。'
}
New-Item -ItemType Directory -Force -Path $outputPath | Out-Null
function Read-Observation([string]$Name, [string]$Argument) {
    $outFile = Join-Path $outputPath "$Name.json"
    $errFile = Join-Path $outputPath "$Name-error.log"
    $process = Start-Process -FilePath $binaryPath -ArgumentList $Argument -WorkingDirectory $projectPath -WindowStyle Hidden -RedirectStandardOutput $outFile -RedirectStandardError $errFile -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "$Name failed: $(Get-Content -LiteralPath $errFile -Raw)" }
    Get-Content -LiteralPath $outFile -Raw | ConvertFrom-Json
}
Push-Location -LiteralPath $projectPath
$app = $null
try {
    $before = Read-Observation 'before' '--desktop-appearance-check'
    $configPath = Join-Path $outputPath 'workspace.json'
    $app = Start-Process -FilePath $binaryPath -ArgumentList @('--workspace', '--smoke-test', '--config', "`"$configPath`"") -WorkingDirectory $projectPath -WindowStyle Hidden -RedirectStandardOutput (Join-Path $outputPath 'workspace.log') -RedirectStandardError (Join-Path $outputPath 'workspace-error.log') -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(3)
    do {
        Start-Sleep -Milliseconds 100
        $running = Read-Observation 'running' '--running-status'
        if ($app.HasExited) { throw '工作区在观测前已退出' }
    } while (($running.process_id -ne $app.Id -or @($running.surfaces).Count -eq 0) -and [DateTime]::UtcNow -lt $deadline)
    if ($running.process_id -ne $app.Id -or -not $running.controller_responding -or @($running.surfaces).Count -eq 0) { throw '未观测到本次测试创建的工作区' }
    $during = Read-Observation 'during' '--desktop-appearance-check'
    if (-not $app.WaitForExit(15000)) { throw '工作区没有按预期正常退出' }
    if ($app.ExitCode -ne 0) { throw '工作区运行失败' }
    $after = Read-Observation 'after' '--desktop-appearance-check'
    $reference = $before | ConvertTo-Json -Compress
    if (($during | ConvertTo-Json -Compress) -ne $reference -or ($after | ConvertTo-Json -Compress) -ne $reference) { throw '原生桌面状态发生变化，检查 before/during/after.json；测试期间的人工操作也可能影响结果' }
    $result = [ordered]@{ native_desktop_preservation='passed'; explorer_process=$before.process; original_window=$before.window; native_items=$before.count; colors_font_styles_selection_and_visibility_unchanged=$true; files_changed=$false; synthetic_mouse_input=$false; manual_visual_verification='pending' }
    $result | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $outputPath 'result.json') -Encoding utf8
    $result | ConvertTo-Json
} finally {
    if ($app -and -not $app.HasExited) {
        # Only our known test process can still hold the lock: the precondition
        # rejects other instances. Request its normal exit, never kill Explorer.
        Start-Process -FilePath $binaryPath -ArgumentList '--quit' -WindowStyle Hidden -Wait
        $null = $app.WaitForExit(5000)
    }
    Pop-Location
}
