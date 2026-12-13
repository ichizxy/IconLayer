param([Parameter(Mandatory)][string]$Path)
$ErrorActionPreference = 'Stop'
$outputRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot 'output')) + [IO.Path]::DirectorySeparatorChar
$directory = (Resolve-Path -LiteralPath $Path).Path
if (!$directory.StartsWith($outputRoot, [StringComparison]::OrdinalIgnoreCase)) { throw 'Expected a directory under test/output' }
$completion = Get-Content -Raw -LiteralPath (Join-Path $directory 'completion.json') | ConvertFrom-Json
$metadata = Get-Content -Raw -LiteralPath (Join-Path $directory 'metadata.json') | ConvertFrom-Json
$samples = @(Get-Content -LiteralPath (Join-Path $directory 'samples.jsonl') | ForEach-Object { $_ | ConvertFrom-Json })
if ($samples.Count -lt 2) { throw 'At least two samples are needed' }
function Get-Range($Values) {
    $available = @($Values | Where-Object { $null -ne $_ })
    if ($available.Count -eq 0) { return $null }
    $range = $available | Measure-Object -Minimum -Maximum
    return [ordered]@{ first=$available[0]; last=$available[-1]; min=$range.Minimum; max=$range.Maximum }
}
$report = @($metadata.tracked | ForEach-Object {
    $identity = $_
    $processRows = @($samples | ForEach-Object { $_.processes | Where-Object id -eq $identity.id })
    $cpu = @($processRows | Where-Object { $_.present -and $null -ne $_.cpu_seconds })
    $cpuElapsed = if ($cpu.Count -ge 2) { ([decimal]$cpu[-1].cpu_timestamp_100ns - [decimal]$cpu[0].cpu_timestamp_100ns) / 10000000 } else { 0 }
    $cpuDelta = if ($cpuElapsed -gt 0 -and $cpu[-1].cpu_seconds -ge $cpu[0].cpu_seconds) { $cpu[-1].cpu_seconds - $cpu[0].cpu_seconds } else { $null }
    $prefix = '^pid_' + $identity.id + '_'
    $gpuPercentages = @()
    $gpuWeighted = 0.0
    $gpuDuration = 0.0
    $invalidIntervals = 0
    $invalidCounters = @()
    for ($index = 1; $index -lt $samples.Count; $index++) {
        $previous = @{}
        foreach ($engine in ($samples[$index-1].gpu_engines | Where-Object Name -Match $prefix)) { $previous[$engine.Name] = $engine }
        $interval = @()
        $invalid = $false
        foreach ($engine in ($samples[$index].gpu_engines | Where-Object Name -Match $prefix)) {
            $old = $previous[$engine.Name]
            if ($null -eq $old) { continue }
            $time = [decimal]$engine.Timestamp_Sys100NS - [decimal]$old.Timestamp_Sys100NS
            $active = [decimal]$engine.UtilizationPercentage - [decimal]$old.UtilizationPercentage
            $reason = if ($time -le 0) { 'nonpositive elapsed time' }
                elseif ($active -lt 0) { 'counter reset' }
                elseif ($engine.Frequency_Sys100NS -ne 10000000 -or $old.Frequency_Sys100NS -ne 10000000) { 'unexpected frequency' }
                elseif ($active -gt $time) { 'active time exceeds elapsed time' }
                else { $null }
            if ($reason) {
                $invalid = $true
                $invalidCounters += [ordered]@{
                    sample_index=$samples[$index].index; engine=$engine.Name; reason=$reason
                    active_delta_100ns=$active; elapsed_delta_100ns=$time
                    raw_percent=if ($time -gt 0) { [double](100*$active/$time) } else { $null }
                }
                continue
            }
            # The raw counter qualifier is PERF_100NSEC_TIMER (542180608).
            $interval += [ordered]@{ percent=[double](100*$active/$time); seconds=[double]($time/10000000) }
        }
        # One invalid engine makes the busiest engine for this interval unknown.
        # Never clamp an outlier or silently replace it with another valid engine.
        if ($invalid) { $invalidIntervals++; continue }
        if ($interval.Count -gt 0) {
            $busiest = $interval | Sort-Object { $_.percent } -Descending | Select-Object -First 1
            $gpuPercentages += $busiest.percent
            $gpuWeighted += $busiest.percent * $busiest.seconds
            $gpuDuration += $busiest.seconds
        }
    }
    $memory = @($samples | ForEach-Object { $_.gpu_memory | Where-Object Name -Match $prefix })
    [ordered]@{
        id=$identity.id; name=$identity.name
        present_samples=@($processRows | Where-Object present).Count
        cpu_delta_seconds=$cpuDelta; cpu_elapsed_seconds=$cpuElapsed
        cpu_percent_of_one_core=if ($null -ne $cpuDelta) { 100*$cpuDelta/$cpuElapsed } else { $null }
        cpu_percent_of_machine=if ($null -ne $cpuDelta) { 100*$cpuDelta/$cpuElapsed/$metadata.logical_processors } else { $null }
        working_set=(Get-Range @($processRows.working_set)); private_bytes=(Get-Range @($processRows.private_bytes))
        handles=(Get-Range @($processRows.handles)); gdi=(Get-Range @($processRows.gdi)); user=(Get-Range @($processRows.user))
        gpu_intervals=$gpuPercentages.Count; gpu_invalid_intervals=$invalidIntervals
        gpu_invalid_or_reset_counters=$invalidCounters.Count; gpu_counter_anomalies=$invalidCounters
        gpu_coverage_complete=($gpuPercentages.Count -eq $samples.Count-1)
        gpu_busiest_engine_percent_mean=if ($gpuPercentages.Count -eq $samples.Count-1 -and $gpuDuration -gt 0) { $gpuWeighted/$gpuDuration } else { $null }
        gpu_busiest_engine_percent_max=if ($gpuPercentages.Count -eq $samples.Count-1) { ($gpuPercentages | Measure-Object -Maximum).Maximum } else { $null }
        gpu_valid_intervals_only=[ordered]@{
            seconds=$gpuDuration
            busiest_engine_percent_mean=if ($gpuDuration -gt 0) { $gpuWeighted/$gpuDuration } else { $null }
            busiest_engine_percent_max=if ($gpuPercentages.Count -gt 0) { ($gpuPercentages | Measure-Object -Maximum).Maximum } else { $null }
        }
        gpu_memory_by_adapter=@($memory | Group-Object Name | ForEach-Object {
            [ordered]@{ adapter_instance=$_.Name; dedicated=(Get-Range @($_.Group.DedicatedUsage)); shared=(Get-Range @($_.Group.SharedUsage)) }
        })
    }
})
$summary = [ordered]@{
    samples=$samples.Count; elapsed_seconds=$samples[-1].elapsed_seconds-$samples[0].elapsed_seconds
    completion_reason=$completion.reason; logical_processors=$metadata.logical_processors
    counter_errors=@($samples | ForEach-Object { $_.counter_errors } | Sort-Object -Unique)
    processes=$report
    interpretation='Observed ambient run, not a controlled incremental cost or acceptance threshold. GPU uses interval busiest engine, not sum of engines. Invalid engine counters invalidate the entire interval; incomplete coverage leaves whole-run mean/max null and reports valid intervals separately. GPU memory is per process/adapter and must not be summed across processes. Missing counters remain null.'
}
$summary | ConvertTo-Json -Depth 9 | Set-Content -Encoding utf8 -LiteralPath (Join-Path $directory 'summary.json')
$summary | ConvertTo-Json -Depth 9
