#requires -Version 5.1
<#
.SYNOPSIS
Check dependency boundaries and run native unit tests for every non-host library.
.EXAMPLE
.\src\tools\Test-Kernel.ps1
.EXAMPLE
.\src\tools\Test-Kernel.ps1 -Target wasm32-unknown-unknown -Json
.DESCRIPTION
Uses the offline Cargo cache and locked workspace. -Target adds a compile
check for an installed target; tests still run natively. -Json writes one
report to stdout. Failure returns exit code 1 with the stage and reason.
#>
[CmdletBinding(PositionalBinding=$false)]
param([string] $Target, [switch] $Json)

$ErrorActionPreference = 'Stop'
$report = [ordered]@{
    ok = $false
    stage = 'metadata'
    packages = @()
    target = $Target
    error = $null
}

function Invoke-Cargo {
    # Windows PowerShell treats redirected native stderr as error records.
    $ErrorActionPreference = 'Continue'
    $log = & $cargo @args --locked --offline --quiet --manifest-path src/Cargo.toml 2>&1
    if ($LASTEXITCODE) { throw "cargo $($args[0]) ($LASTEXITCODE): $($log -join [Environment]::NewLine)" }
    $log | Where-Object { $_ -is [string] }
}

function Assert-Portable($id, $path) {
    if ($seen.ContainsKey($id)) { return }
    $seen[$id] = $true
    $name = $packages[$id].name
    if (!$name -or !$nodes[$id]) { throw "Missing Cargo dependency: $id" }
    $path += $name
    if ($id -eq $metadata.resolve.root -or $name -match '^(windows|winapi)([-_]|$)') {
        throw "Forbidden dependency: $path"
    }
    foreach ($dependency in $nodes[$id].dependencies) {
        Assert-Portable $dependency "$path -> "
    }
}

Push-Location -LiteralPath (Join-Path $PSScriptRoot '..\..')
try {
    $cargo = (Get-Command cargo -CommandType Application).Source
    # No platform filter: include target-specific, optional, build and dev edges.
    $metadata = Invoke-Cargo metadata --format-version 1 --all-features | ConvertFrom-Json
    $packages = @{}
    $nodes = @{}
    foreach ($package in $metadata.packages) { $packages[$package.id] = $package }
    foreach ($node in $metadata.resolve.nodes) { $nodes[$node.id] = $node }

    $report.stage = 'boundary'
    if (!$metadata.resolve.root) { throw 'Expected the host at the workspace root.' }
    $libraries = foreach ($id in $metadata.workspace_members) {
        if ($id -eq $metadata.resolve.root) { continue }
        $package = $packages[$id]
        if ($package.targets.kind -match '^(lib|rlib|dylib|cdylib|staticlib|proc-macro)$') { $package }
    }
    $report.packages = @($libraries.name | Sort-Object)
    $kernel = $libraries | Where-Object { $_.name -eq 'icon-kernel' }
    if (!$kernel) { throw 'Missing icon-kernel workspace library.' }
    if ($kernel.dependencies) {
        throw "icon-kernel must have no dependencies: $($kernel.dependencies.name -join ', ')"
    }
    $seen = @{}
    foreach ($library in $libraries) { Assert-Portable $library.id '' }

    $report.stage = 'test'
    $buildDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $selection = @('--lib', '--target-dir', $buildDir)
    foreach ($name in $report.packages) { $selection += @('-p', $name) }
    $tests = Invoke-Cargo test @selection
    if (!$Json) { $tests }
    if ($Target) {
        $report.stage = 'check'
        $null = Invoke-Cargo check @selection "--target=$Target"
    }
    $report.stage = 'done'
    $report.ok = $true
} catch {
    $report.error = $_.Exception.Message
} finally {
    Pop-Location
}

if ($Json) { $report | ConvertTo-Json -Compress }
elseif ($report.ok) {
    "Passed: $($report.packages -join ', ')"
    if ($Target) { "Checked: $Target" }
} else {
    [Console]::Error.WriteLine("$($report.stage): $($report.error)")
}
if (!$report.ok) { exit 1 }
