[CmdletBinding()]
param([string]$RunName = 'run-fixture')

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$evidence = Join-Path $project 'test/output/self-draw-desktop'
if ($RunName -notmatch '^[a-zA-Z0-9][a-zA-Z0-9_-]*$') { throw 'RunName must be a single safe directory name.' }
# Never overwrite or clear an existing directory, even on a repeated run.
$root = Join-Path $evidence $RunName
if (Test-Path -LiteralPath $root) { throw "Run directory already exists: $root; use a new -RunName." }
foreach ($part in @((Join-Path $project 'test'), (Join-Path $project 'test/output'), $evidence)) {
    if (Test-Path -LiteralPath $part) {
        if ((Get-Item -LiteralPath $part -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Refusing to write through a reparse point: $part"
        }
    }
}
$null = New-Item -Path $root -ItemType Directory -Force
$assets = Join-Path $root '03 目标文件夹'
$null = New-Item -Path $assets -ItemType Directory

$utf8 = [Text.UTF8Encoding]::new($false)
[IO.File]::WriteAllText((Join-Path $root '01 计划.txt'), "可丢弃的自绘桌面夹具。`n", $utf8)
[IO.File]::WriteAllText((Join-Path $root '04 这是一段用于观察中文长名称如何自动换行和截断的测试文件名.txt'), "用于对照换行、截断和焦点。`n", $utf8)
[IO.File]::WriteAllText((Join-Path $root '05 Alpha.txt'), "框选第二组：第一个项目。`n", $utf8)
[IO.File]::WriteAllText((Join-Path $root '06 Bravo.txt'), "框选第二组：第二个项目。`n", $utf8)
[IO.File]::WriteAllText((Join-Path $root '07 Charlie.txt'), "框选第二组：第三个项目。`n", $utf8)
[IO.File]::WriteAllText((Join-Path $assets '安全打开-验证标记.txt'), "仅供验证打开的是夹具文件夹。`n", $utf8)

# Real multi-resolution ICO, not a flattened image. The asymmetric silhouette,
# transparent corners/holes and translucent 2px band expose any resampling halo.
$images = foreach ($size in @(32, 48, 72, 96, 256)) {
    $stream = [IO.MemoryStream]::new()
    $pixel = [IO.BinaryWriter]::new($stream)
    try {
        $pixel.Write([int]40); $pixel.Write([int]$size); $pixel.Write([int]($size * 2))
        $pixel.Write([uint16]1); $pixel.Write([uint16]32); $pixel.Write([byte[]]::new(24))
        $maskStride = [int][Math]::Ceiling($size / 32) * 4
        $mask = [byte[]]::new($maskStride * $size)
        for ($y=$size-1; $y -ge 0; $y--) {
            $row = [byte[]]::new($size * 4)
            for ($x=0; $x -lt $size; $x++) {
                $nx = ($x + 0.5) * 2 / $size - 1; $ny = ($y + 0.5) * 2 / $size - 1
                $outer = [Math]::Sqrt(($nx / 0.85) * ($nx / 0.85) + ($ny / 0.78) * ($ny / 0.78))
                $hole = [Math]::Sqrt(($nx - 0.28) * ($nx - 0.28) + ($ny + 0.21) * ($ny + 0.21))
                $edge = [Math]::Min((1 - $outer) * $size * 0.45, ($hole - 0.36) * $size * 0.5)
                $alpha = [int][Math]::Min(255, [Math]::Max(0, $edge * 82))
                if ($alpha -gt 0) {
                    $rgb = if ($nx + $ny -gt 0.06) { @(247, 182, 55) } else { @(34, 211, 197) }
                    $row[$x * 4] = $rgb[2]; $row[$x * 4 + 1] = $rgb[1]
                    $row[$x * 4 + 2] = $rgb[0]; $row[$x * 4 + 3] = $alpha
                } else {
                    $pos = ($size - 1 - $y) * $maskStride + [int][Math]::Floor($x / 8)
                    $mask[$pos] = $mask[$pos] -bor (0x80 -shr ($x % 8))
                }
            }
            $pixel.Write($row)
        }
        $pixel.Write($mask)
        $pixel.Flush()
        [pscustomobject]@{ Size = $size; Bytes = $stream.ToArray() }
    } finally { $pixel.Dispose(); $stream.Dispose() }
}
$ico = Join-Path $root '08 透明边缘.ico'
$writer = [IO.BinaryWriter]::new([IO.File]::Create($ico))
try {
    $writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$images.Count)
    $offset = 6 + 16 * $images.Count
    foreach ($item in $images) {
        $writer.Write([byte]($item.Size % 256)); $writer.Write([byte]($item.Size % 256))
        $writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]32)
        $writer.Write([uint32]$item.Bytes.Length); $writer.Write([uint32]$offset)
        $offset += $item.Bytes.Length
    }
    foreach ($item in $images) { $writer.Write([byte[]]$item.Bytes) }
} finally { $writer.Dispose() }
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut((Join-Path $root '02 透明边缘快捷方式.lnk'))
$link.TargetPath = $assets
$link.WorkingDirectory = $root
$link.IconLocation = "$ico,0"
$link.Description = '仅打开夹具目标文件夹'
$link.Save()
[IO.File]::WriteAllText((Join-Path $root '.self-draw-desktop-fixture'), 'self-draw-desktop-fixture-v1', $utf8)
$root
