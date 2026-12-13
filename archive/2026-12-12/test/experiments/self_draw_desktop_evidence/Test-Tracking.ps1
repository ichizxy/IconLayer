[CmdletBinding()]
param(
    [Parameter(Mandatory)][int]$ProcessId,
    [Parameter(Mandatory)][ValidatePattern('^[a-z][a-z0-9-]+\.json$')][string]$StateFile,
    [ValidatePattern('^[0-9a-zA-Z][a-zA-Z0-9_-]+$')][string]$ModifierFixture
)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$output = Join-Path $project 'test/output/self-draw-desktop'
$p = Get-Process -Id $ProcessId
if ($p.ProcessName -ne 'self_draw_desktop' -or $p.MainWindowTitle -ne '自绘桌面预览') { throw 'Not the dedicated self-draw preview.' }
$statePath = Join-Path $output $StateFile
if (-not ('DesktopEvidence.Tracking' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace DesktopEvidence {
public static class Tracking {
    [DllImport("user32.dll",EntryPoint="PostMessageW",SetLastError=true)] static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr dpi);
    public static void Post(IntPtr hwnd, int expected, uint msg, int value, int x=0, int y=0) {
        uint actual; GetWindowThreadProcessId(hwnd,out actual);
        if(expected!=actual) throw new InvalidOperationException("Preview HWND changed owner");
        var previous=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try { if(!PostMessage(hwnd,msg,new IntPtr(value),new IntPtr((x&65535)|(y<<16)))) throw new InvalidOperationException("PostMessage failed"); }
        finally { if(previous!=IntPtr.Zero) SetThreadDpiAwarenessContext(previous); }
    }
}
}
'@
}
function Read-State {
    Start-Sleep -Milliseconds 120
    Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json
}
function Send-Step([uint32]$Message,[int]$Value,[int]$X=0,[int]$Y=0) {
    [DesktopEvidence.Tracking]::Post($p.MainWindowHandle,$ProcessId,$Message,$Value,$X,$Y)
}
function Digest-State($s) {
    [ordered]@{captured=$s.captured; selected=$s.selected; focus=$s.focus; marquee=$s.marquee; drag=$s.drag; action=$s.last_action; positions=@($s.items|Sort-Object id|ForEach-Object { [ordered]@{id=$_.id;cell=$_.cell} })}
}

$before = Read-State
if (-not $before.active -or $before.captured -or $before.dpi -ne 144) { throw 'Expected this window focused, idle and at fixture DPI 144.' }
if ($ModifierFixture) {
    if($ModifierFixture -notlike "run-$ProcessId-*") { throw 'Run modifier tests only against this process-created fixture.' }
    $fixture = Join-Path $output $ModifierFixture
    if ((Get-Content -LiteralPath (Join-Path $fixture '.self-draw-desktop-fixture') -Raw) -cne 'self-draw-desktop-fixture-v1') { throw 'Fixture guard missing.' }
    $fixtureItem=Get-Item -LiteralPath $fixture -Force
    $folderItem=Get-Item -LiteralPath (Join-Path $fixture '03 目标文件夹') -Force
    foreach($entry in @($fixtureItem,$folderItem)) {
        if($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Refusing a reparse point.' }
    }
    $existing=@(Get-ChildItem -LiteralPath $folderItem.FullName -Force | ForEach-Object Name)
    if($existing.Count -ne 1 -or $existing[0] -cne '安全打开-验证标记.txt') { throw 'Use a clean, newly generated fixture.' }
    $dest=$before.items | Where-Object id -eq 2
    $dx=[int](($dest.icon[0]+$dest.icon[2])/2); $dy=[int](($dest.icon[1]+$dest.icon[3])/2)
    function Drop-Modified([int]$Id,[int]$Mask) {
        $item=(Read-State).items | Where-Object id -eq $Id
        $sx=[int](($item.icon[0]+$item.icon[2])/2); $sy=[int](($item.icon[1]+$item.icon[3])/2)
        Send-Step 0x201 1 $sx $sy
        Send-Step 0x200 ($Mask -bor 1) $dx $dy
        $during=Read-State
        Send-Step 0x202 $Mask $dx $dy
        Start-Sleep -Milliseconds 350
        $after=Read-State
        [ordered]@{during=$during.drag;action=$after.last_action;sourceIconVisible=(@($after.items|Where-Object id -eq $Id).Count -eq 1);captured=$after.captured}
    }
    $copy=Drop-Modified 4 8
    $original=Join-Path $fixture '05 Alpha.txt'; $copyPath=Join-Path $folderItem.FullName '05 Alpha.txt'
    $copyFiles=(Test-Path -LiteralPath $original) -and (Test-Path -LiteralPath $copyPath) -and [Linq.Enumerable]::SequenceEqual([IO.File]::ReadAllBytes($original),[IO.File]::ReadAllBytes($copyPath))
    $link=Drop-Modified 5 12
    $shell=New-Object -ComObject WScript.Shell
    $links=@(Get-ChildItem -LiteralPath $folderItem.FullName -Filter '*.lnk' | ForEach-Object {
        $shortcut=$shell.CreateShortcut($_.FullName)
        [ordered]@{name=$_.Name;target=$shortcut.TargetPath;matchesFixtureFile=($shortcut.TargetPath -ieq (Join-Path $fixture '06 Bravo.txt'))}
    })
    $result=[ordered]@{scope='Only verified preview HWND; actual Shell filesystem actions on its disposable fixture; not physical modifier gestures';copy=$copy;copyFilesIdentical=$copyFiles;link=$link;links=$links;linkSourceExists=(Test-Path -LiteralPath (Join-Path $fixture '06 Bravo.txt'))}
    $result|ConvertTo-Json -Depth 8|Set-Content -LiteralPath (Join-Path $output 'folder-modifier-messages.json') -Encoding utf8
    $result|ConvertTo-Json -Depth 8
    return
}
$pressX=$before.grid.spacing[0]+55; $endX=$before.grid.icon_inset[0]+55; $endY=$before.grid.spacing[1]+100
Send-Step 0x201 1 $pressX 5
Send-Step 0x200 1 $endX $endY
$marquee = Read-State
Send-Step 0x100 27
Send-Step 0x202 0 $endX $endY
$marqueeCancelled = Read-State
$item = $before.items | Where-Object id -eq 6
$startX = [int](($item.icon[0]+$item.icon[2])/2)
$startY = [int](($item.icon[1]+$item.icon[3])/2)
$targetX = $startX+$before.grid.spacing[0]
Send-Step 0x201 1 $startX $startY
Send-Step 0x200 1 $targetX $startY
$drag = Read-State
& (Join-Path $PSScriptRoot 'Capture-Preview.ps1') -ProcessId $ProcessId -Frame 'selfdraw-drag-in-progress' | Out-Null
Send-Step 0x100 27
Send-Step 0x202 0 $targetX $startY
$dragCancelled = Read-State
$same = (Digest-State $before).positions | ConvertTo-Json -Depth 4 -Compress
$result = [ordered]@{
    scope='PostMessage delivered only to the verified test HWND; not workstation-wide input';
    before=(Digest-State $before); marquee=(Digest-State $marquee); marqueeCancelled=(Digest-State $marqueeCancelled); drag=(Digest-State $drag); dragCancelled=(Digest-State $dragCancelled);
    marqueeWorked=($marquee.captured -and $null -ne $marquee.marquee -and !$marqueeCancelled.captured -and $null -eq $marqueeCancelled.marquee);
    dragWorked=($drag.captured -and @($drag.drag.placements).Count -eq 1 -and !$dragCancelled.captured -and $null -eq $dragCancelled.drag -and $same -ceq ((Digest-State $dragCancelled).positions|ConvertTo-Json -Depth 4 -Compress))
}
$json=$result|ConvertTo-Json -Depth 9
$json | Set-Content -LiteralPath (Join-Path $output 'tracking-messages.json') -Encoding utf8
[pscustomobject]@{marqueeWorked=$result.marqueeWorked;dragWorked=$result.dragWorked;placement=$drag.drag.placements}
