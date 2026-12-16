#requires -Version 5.1
[CmdletBinding()]
param([ValidateSet('exe','portable','clean','menu')] [string] $Mode = 'exe')
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath("$PSScriptRoot\..\..")
$build = "$root\target\desktop-app"
$dist = "$root\dist"

if ($Mode -eq 'menu') {
    Write-Host "IconLayer`n`n  1. 单 EXE`n  2. 便携文件夹`n  3. 清理构建缓存`n  0. 退出"
    switch (Read-Host '请选择') {
        '1' { $Mode = 'exe' }
        '2' { $Mode = 'portable' }
        '3' { $Mode = 'clean' }
        '0' { return }
        default { throw '请输入 0、1、2 或 3。' }
    }
}

function Ensure-Directory([string] $Path) {
    $item = [IO.Directory]::CreateDirectory($Path)
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "不使用链接目录：$Path"
    }
}

# Only disposable check runs from this builder. Never recurse through a link.
function Remove-CheckRun([string] $Path) {
    $full = [IO.Path]::GetFullPath($Path)
    if ([IO.Path]::GetDirectoryName($full) -ne $build -or
        [IO.Path]::GetFileName($full) -notmatch $runPattern) {
        throw "非构建检查目录：$full"
    }
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($full)
    while ($pending.Count) {
        $dir = $pending.Pop()
        if ([IO.File]::GetAttributes($dir) -band [IO.FileAttributes]::ReparsePoint) {
            throw "保留含链接的目录：$dir"
        }
        foreach ($item in Get-ChildItem -Force -LiteralPath $dir) {
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "保留含链接的目录：$dir"
            }
            if ($item.PSIsContainer) { $pending.Push($item.FullName) }
        }
    }
    Remove-Item -LiteralPath $full -Recurse -Force
}

function Test-Available([string] $Path) {
    if (!(Test-Path -LiteralPath $Path)) { return $true }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $item.VersionInfo.ProductName -ne 'IconLayer') { return $false }
    try {
        [IO.File]::Open($Path, 'Open', 'ReadWrite', 'None').Dispose()
        return $true
    } catch { return $false }
}

$runPattern = '^verify-[0-9a-f]{32}$'
Ensure-Directory "$root\target"
Ensure-Directory $build
Ensure-Directory $dist
$lock = [IO.File]::Open("$build\.build.lock", 'OpenOrCreate', 'ReadWrite', 'None')
$run = $null
try {
    if ($Mode -eq 'clean') {
        Ensure-Directory "$build\release"
        & cargo clean --release --manifest-path "$root\src\Cargo.toml" --target-dir $build
        if ($LASTEXITCODE) { throw "清理失败：$LASTEXITCODE" }
        # Pre-existing verification workspaces have an explicit fixture stamp.
        foreach ($dir in Get-ChildItem -LiteralPath $build -Directory) {
            if ($dir.Name -notmatch $runPattern -or
                ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
            $target = Join-Path $dir.FullName 'target'
            $stamp = Join-Path $target '.icon-layer-test'
            if ([IO.Directory]::Exists($target) -and
                !([IO.File]::GetAttributes($target) -band [IO.FileAttributes]::ReparsePoint) -and
                [IO.File]::Exists($stamp) -and
                !([IO.File]::GetAttributes($stamp) -band [IO.FileAttributes]::ReparsePoint) -and
                [IO.File]::ReadAllText($stamp) -ceq 'IconLayer test 1') {
                Remove-CheckRun $dir.FullName
            }
        }
        return
    }
    $folder = $dist
    $feature = 'desktop'
    $storage = 'profile'
    if ($Mode -eq 'portable') {
        $folder = "$dist\IconLayer"
        $feature = $storage = 'portable'
        Ensure-Directory $folder
    }
    $dest = "$folder\IconLayer.exe"
    if (!(Test-Available $dest)) { throw "无法替换 $dest，请先从托盘退出并恢复桌面。" }
    & cargo rustc --locked --release --manifest-path "$root\src\Cargo.toml" --target-dir $build --features $feature --bin icon-layer -- -C target-feature=+crt-static
    if ($LASTEXITCODE) { throw "Desktop build failed: $LASTEXITCODE" }
    $source = "$build\release\icon-layer.exe"
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($source)
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($source))
    try {
        $reader.BaseStream.Position = 0x3c
        $header = $reader.ReadInt32()
        $reader.BaseStream.Position = $header
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) { throw 'Expected Windows x64' }
        $reader.BaseStream.Position = $header + 24 + 68 # OptionalHeader.Subsystem
        if ($reader.ReadUInt16() -ne 2 -or $version.ProductName -ne 'IconLayer') { throw 'Expected IconLayer GUI' }
    } finally { $reader.Dispose() }

    # Keep the GUI in a fresh directory until both checks have passed. Never
    # launch it without an argument or modify an existing recovery image.
    $run = (New-Item -ItemType Directory -Path $build -Name "verify-$([guid]::NewGuid().ToString('N'))").FullName
    $null = New-Item -ItemType Directory -Path "$run\cwd"
    $checks = "$build\checks-$Mode"
    Ensure-Directory $checks
    $exe = "$run\IconLayer.exe"
    [IO.File]::Copy($source, $exe)
    foreach ($flag in '--check-portable', '--check-recovery') {
        $start = [Diagnostics.ProcessStartInfo]::new($exe, $flag)
        $start.WorkingDirectory = "$run\cwd"
        $start.EnvironmentVariables['ICON_LAYER_TEST_ROOT'] = $run
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        $start.StandardOutputEncoding = $start.StandardErrorEncoding = [Text.Encoding]::UTF8
        $process = [Diagnostics.Process]::Start($start)
        try {
            $stdout = $process.StandardOutput.ReadToEndAsync()
            $stderr = $process.StandardError.ReadToEndAsync()
            $process.WaitForExit()
            [IO.File]::WriteAllText("$checks\$flag.log", $stdout.Result + $stderr.Result)
            if ($process.ExitCode -ne 0) { throw "$flag failed. See $checks\$flag.log" }
            if ($flag -eq '--check-portable' -and
                (!$stdout.Result.Contains('"storage":"' + $storage + '"') -or
                 !$stdout.Result.Contains('"no_arguments":"desktop"') -or
                 !(Test-Path -LiteralPath "$run\target\portable-ready.json"))) {
                throw "Desktop entry check failed. See $checks\$flag.log"
            }
        } finally { $process.Dispose() }
    }

    if ($Mode -eq 'portable') {
        foreach ($name in 'config','data','cache') { Ensure-Directory "$folder\$name" }
    }
    # Replace the executable only. A failed build never touches a working copy.
    if ([IO.File]::Exists($dest)) {
        if (!(Test-Available $dest)) { throw "程序已启动，保留原版：$dest" }
        [IO.File]::Replace($exe, $dest, "$run\previous.exe")
    } else {
        [IO.File]::Move($exe, $dest)
    }
    [pscustomobject]@{ executable = $dest; storage = $storage; checks = $checks } | ConvertTo-Json -Compress
} finally {
    try { if ($run) { Remove-CheckRun $run } } finally { $lock.Dispose() }
}
