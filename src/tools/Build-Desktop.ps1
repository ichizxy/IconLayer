#requires -Version 5.1
# Developer tool only. The published directory contains one GUI executable.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath("$PSScriptRoot\..\..")
$build = "$root\target\desktop-app"

& cargo rustc --locked --release --manifest-path "$root\src\Cargo.toml" --target-dir $build --features desktop --bin icon-layer -- -C target-feature=+crt-static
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
$run = "$build\verify-$([guid]::NewGuid().ToString('N'))"
$null = New-Item -ItemType Directory -Path "$run\cwd"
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
        [IO.File]::WriteAllText("$run\$flag.log", $stdout.Result + $stderr.Result)
        if ($process.ExitCode -ne 0) { throw "$flag failed. See $run\$flag.log" }
        if ($flag -eq '--check-portable' -and
            (!$stdout.Result.Contains('"no_arguments":"desktop"') -or
             !(Test-Path -LiteralPath "$run\target\portable-ready.json"))) {
            throw "Desktop entry check failed. See $run\$flag.log"
        }
    } finally { $process.Dispose() }
}

# A daily-use binary and its recovery process must survive cargo clean.
$dest = "$root\dist\IconLayer-$($version.ProductVersion)-windows-x64"
if (Test-Path -LiteralPath $dest) { $dest += '-' + (Get-Date -Format 'yyyyMMdd-HHmmss') }
$null = New-Item -ItemType Directory -Path $dest
[IO.File]::Move($exe, "$dest\IconLayer.exe")
[pscustomobject]@{ executable = "$dest\IconLayer.exe"; checks = $run } | ConvertTo-Json -Compress
