#requires -Version 5.1
[CmdletBinding(DefaultParameterSetName = 'Review')]
param(
    [Parameter(ParameterSetName = 'Daily')] [switch] $Daily,
    [Parameter(ParameterSetName = 'Restore')] [switch] $Restore
)
$ErrorActionPreference = 'Stop'

# Pin each directory without following reparse points or allowing renames.
Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class DesktopPath {
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern SafeFileHandle CreateFile(string path, int access, int share,
        IntPtr security, int disposition, int flags, IntPtr template);

    public static SafeFileHandle Pin(string path) {
        // OPEN_EXISTING, BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        var h = CreateFile(path, 0, 3, IntPtr.Zero, 3, 0x02200000, IntPtr.Zero);
        if (h.IsInvalid) throw new Win32Exception();
        return h;
    }
}
"@

function Assert-Plain($path) {
    if ([IO.File]::GetAttributes($path) -band [IO.FileAttributes]::ReparsePoint) {
        throw "Reparse point: $path"
    }
}

$pins = [Collections.Generic.List[IDisposable]]::new()
function Pin-Directory([IO.DirectoryInfo] $dir) {
    if (!$dir.Parent) { return }
    Pin-Directory $dir.Parent
    $pins.Add([DesktopPath]::Pin($dir.FullName))
    Assert-Plain $dir.FullName
}

$root = [IO.Path]::GetFullPath("$PSScriptRoot\..\..")
$target = "$root\target"
# Both launchers and --restore must resolve the same executable identity.
$stage = "$target\desktop-test"
$exe = "$stage\icon-layer.exe"
try {
    if (!$Restore) {
        if ($Daily) {
            Write-Host '真实桌面：移动、重命名和删除都会更改实际文件。' -ForegroundColor Yellow
        }
        Pin-Directory $root
        [void][IO.Directory]::CreateDirectory($target)
        Pin-Directory $target
        $buildDir = "$target\debug"
        $buildFlags = @()
        if ($Daily) {
            $buildDir = "$target\release"
            $buildFlags = @('--release')
        }
        [void][IO.Directory]::CreateDirectory($buildDir)
        Pin-Directory $buildDir
        $source = "$buildDir\icon-layer.exe"
        if (Test-Path -LiteralPath $source) { Assert-Plain $source }
        & cargo build @buildFlags --locked --manifest-path src/Cargo.toml --target-dir target --bin icon-layer
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
        Assert-Plain $source
        [void][IO.Directory]::CreateDirectory($stage)
    }
    Pin-Directory $stage
    $previous = Get-Item -LiteralPath $exe -Force -ErrorAction SilentlyContinue
    if ($previous -and ($previous.LinkType -or $previous.PSIsContainer)) {
        throw "Expected an independent file: $exe"
    }
    if (!$Restore) {
        # Cargo hard-links the binary. Publish only a complete, fresh copy.
        $tmp = "$stage\$([IO.Path]::GetRandomFileName())"
        [IO.File]::Copy($source, $tmp, $false)
        try {
            if ($previous) { [IO.File]::Replace($tmp, $exe, [NullString]::Value) }
            else { [IO.File]::Move($tmp, $exe) }
        } catch [IO.IOException] {
            throw "无法更新启动程序。如有桌面会话，请先从托盘退出或运行 Restore-Desktop.cmd。$($_.Exception.Message)"
        } finally {
            [IO.File]::Delete($tmp)
        }
    }
    Assert-Plain $exe
    $pins.Add([IO.File]::Open($exe, 'Open', 'Read', 'Read'))
    if ($Restore) {
        & $exe --restore
    } elseif ($Daily) {
        Write-Host '按 Win+D 查看桌面。在蓝色托盘图标「桌面图标 · 真实操作」中选择「退出并恢复桌面」。'
        & $exe --takeover
    } else {
        Write-Host '只读测试不限时。可随时按 Win+D 查看桌面。'
        Write-Host '单击桌面空白处再按 Esc，或在托盘「桌面图标测试」中选择「退出并恢复桌面」。'
        & $exe --test-desktop
    }
    $code = $LASTEXITCODE
    if ($code -and !$Restore) {
        Write-Host '请检查上方错误。若系统图标未恢复，请运行 Restore-Desktop.cmd。' -ForegroundColor Yellow
    }
    exit $code
} finally {
    foreach ($pin in $pins) { $pin.Dispose() }
}
