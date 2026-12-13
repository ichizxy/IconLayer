param(
    [Parameter(Mandatory)][int]$MainProcessId,
    [ValidateRange(15, 86400)][int]$DurationSeconds = 600,
    [ValidateRange(1, 60)][int]$IntervalSeconds = 15,
    [string]$ConfigPath
)
$ErrorActionPreference = 'Stop'
$projectPath = Split-Path -Parent $PSScriptRoot
$main = Get-Process -Id $MainProcessId
$expectedExecutable = [IO.Path]::GetFullPath((Join-Path $projectPath 'target/release/desktop-organizer.exe'))
if ($main.Path -ne $expectedExecutable) { throw 'Target must be this project release executable' }
$mainStart = $main.StartTime.ToUniversalTime().Ticks
$outputDirectory = Join-Path $projectPath ('test/output/resources-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
if (Test-Path -LiteralPath $outputDirectory) { throw 'Resource output already exists' }
New-Item -ItemType Directory -Path $outputDirectory | Out-Null
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class DesktopResourceProbe {
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("user32.dll")] static extern uint GetGuiResources(IntPtr process, uint kind);
    public static uint[] Read(int pid) {
        IntPtr handle = OpenProcess(0x0400, false, pid);
        if (handle == IntPtr.Zero) return null;
        try { return new uint[] { GetGuiResources(handle, 0), GetGuiResources(handle, 1) }; }
        finally { CloseHandle(handle); }
    }
}
'@
$processes = @(Get-CimInstance Win32_Process -Filter "Name='desktop-organizer.exe' OR Name='dwm.exe' OR Name='explorer.exe' OR Name='wallpaper64.exe' OR Name='wallpaper32.exe'")
$tracked = @($processes | Where-Object {
    $_.ProcessId -eq $MainProcessId -or $_.ParentProcessId -eq $MainProcessId -or $_.Name -ne 'desktop-organizer.exe'
} | ForEach-Object {
    [ordered]@{ id=[int]$_.ProcessId; name=$_.Name; created=$_.CreationDate.ToUniversalTime().ToString('o') }
})
$tracked += [ordered]@{ id=$PID; name='resource-collector'; created=(Get-Process -Id $PID).StartTime.ToUniversalTime().ToString('o') }
$ids = @($tracked | ForEach-Object { $_.id })
$processFilter = ($ids | ForEach-Object { "ProcessId=$_" }) -join ' OR '
$cpuFilter = ($ids | ForEach-Object { "IDProcess=$_" }) -join ' OR '
$gpuFilter = ($ids | ForEach-Object { "Name LIKE 'pid_$($_)_%'" }) -join ' OR '
$configStats = $null
if ($ConfigPath) {
    $config = Get-Content -Raw -LiteralPath $ConfigPath | ConvertFrom-Json
    $configStats = [ordered]@{
        groups=$config.groups.Count
        collapsed=@($config.groups | Where-Object { $_.layout.collapsed }).Count
        animation_fps=$config.preferences.animation_fps
        sha256=(Get-FileHash -LiteralPath $ConfigPath -Algorithm SHA256).Hash
    }
}
$metadata = [ordered]@{
    started_utc=[DateTime]::UtcNow.ToString('o'); requested_seconds=$DurationSeconds
    interval_seconds=$IntervalSeconds; main_process_id=$MainProcessId
    logical_processors=[Environment]::ProcessorCount; tracked=$tracked; config=$configStats
    executable_sha256=(Get-FileHash -LiteralPath $expectedExecutable -Algorithm SHA256).Hash
    gpu=@(Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion)
    scope='read-only observation of existing processes; no launch, stop, visibility or file changes'
    limitations='Ambient workload, no A/B baseline; compiler/collector/other apps may affect DWM/GPU. Missing counters are null/errors, not zero.'
}
$metadata | ConvertTo-Json -Depth 7 | Set-Content -Encoding utf8 -LiteralPath (Join-Path $outputDirectory 'metadata.json')
$outputDirectory | Set-Content -Encoding utf8 -LiteralPath (Join-Path $projectPath 'test/output/resources.latest')
$stopwatch = [Diagnostics.Stopwatch]::StartNew()
$next = 0.0
$index = 0
$reason = 'duration completed'
while ($true) {
    $observed = Get-Process -Id $MainProcessId -ErrorAction SilentlyContinue
    if (!$observed -or $observed.StartTime.ToUniversalTime().Ticks -ne $mainStart) {
        $reason = 'original main process exited; sampling stopped without restarting it'
        break
    }
    $errors = @()
    try { $identities = @(Get-CimInstance Win32_Process -Filter $processFilter) }
    catch { $identities = @(); $errors += "Process identity: $($_.Exception.Message)" }
    try { $cpu = @(Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter $cpuFilter) }
    catch { $cpu = @(); $errors += "CPU counter: $($_.Exception.Message)" }
    try { $gpu = @(Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -Filter $gpuFilter) }
    catch { $gpu = @(); $errors += "GPU counter: $($_.Exception.Message)" }
    try { $gpuMemory = @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -Filter $gpuFilter) }
    catch { $gpuMemory = @(); $errors += "GPU memory: $($_.Exception.Message)" }
    $samples = @($tracked | ForEach-Object {
        $identity = $_
        $process = Get-Process -Id $identity.id -ErrorAction SilentlyContinue
        # DWM's Process.StartTime may be unavailable; CIM exposes its creation
        # time without elevation. The collector's saved StartTime has 100 ns
        # precision, compared with CIM microseconds. Reject PID reuse/unavailable
        # identity instead of attributing counters to the original process.
        $expectedStart = [DateTime]::Parse($identity.created).ToUniversalTime().Ticks
        $currentIdentity = $identities | Where-Object ProcessId -eq $identity.id | Select-Object -First 1
        if (!$currentIdentity -or !$currentIdentity.CreationDate -or
            [Math]::Abs($currentIdentity.CreationDate.ToUniversalTime().Ticks - $expectedStart) -ge 10) {
            $process = $null
        }
        $counter = $cpu | Where-Object IDProcess -eq $identity.id | Select-Object -First 1
        if (!$process) { $counter = $null }
        $resources = if ($process) { [DesktopResourceProbe]::Read($identity.id) } else { $null }
        [ordered]@{
            id=$identity.id; name=$identity.name; present=($null -ne $process)
            cpu_seconds=if ($counter) { [double]$counter.PercentProcessorTime / 10000000 } else { $null }
            cpu_timestamp_100ns=if ($counter) { $counter.Timestamp_Sys100NS } else { $null }
            working_set=if ($process) { $process.WorkingSet64 } else { $null }
            private_bytes=if ($process) { $process.PrivateMemorySize64 } else { $null }
            handles=if ($process) { $process.HandleCount } else { $null }
            gdi=if ($null -ne $resources) { $resources[0] } else { $null }
            user=if ($null -ne $resources) { $resources[1] } else { $null }
        }
    })
    $presentIds = @($samples | Where-Object present | ForEach-Object { $_.id })
    $gpu = @($gpu | Where-Object { $_.Name -match '^pid_(\d+)_' -and [int]$Matches[1] -in $presentIds })
    $gpuMemory = @($gpuMemory | Where-Object { $_.Name -match '^pid_(\d+)_' -and [int]$Matches[1] -in $presentIds })
    $sample = [ordered]@{
        index=$index; elapsed_seconds=$stopwatch.Elapsed.TotalSeconds; utc=[DateTime]::UtcNow.ToString('o')
        processes=$samples
        gpu_engines=@($gpu | Select-Object Name,RunningTime,UtilizationPercentage,Timestamp_Sys100NS,Frequency_Sys100NS)
        gpu_memory=@($gpuMemory | Select-Object Name,DedicatedUsage,SharedUsage,TotalCommitted)
        counter_errors=$errors
    }
    $sample | ConvertTo-Json -Depth 6 -Compress | Add-Content -Encoding utf8 -LiteralPath (Join-Path $outputDirectory 'samples.jsonl')
    if ($index % 4 -eq 0) { "sample $index, elapsed $([int]$stopwatch.Elapsed.TotalSeconds)s, output $outputDirectory" }
    $index++
    if ($stopwatch.Elapsed.TotalSeconds -ge $DurationSeconds) { break }
    $next += $IntervalSeconds
    $remaining = [Math]::Min($next, $DurationSeconds) - $stopwatch.Elapsed.TotalSeconds
    if ($remaining -gt 0) { Start-Sleep -Milliseconds ([int]($remaining * 1000)) }
}
[ordered]@{ completed_utc=[DateTime]::UtcNow.ToString('o'); samples=$index; elapsed_seconds=$stopwatch.Elapsed.TotalSeconds; reason=$reason } |
    ConvertTo-Json | Set-Content -Encoding utf8 -LiteralPath (Join-Path $outputDirectory 'completion.json')
"completed: $reason; $outputDirectory"
