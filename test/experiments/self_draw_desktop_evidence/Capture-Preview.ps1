[CmdletBinding()]
param(
    [Parameter(Mandatory)][int]$ProcessId,
    [Parameter(Mandatory)][ValidatePattern('^[a-z][a-z0-9-]+$')][string]$Frame,
    [int]$Width = 240,
    [int]$Height = 1210,
    [ValidateSet('Window','Screen')][string]$Mode = 'Window'
)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$output = Join-Path $project 'test/output/self-draw-desktop'
$p = Get-Process -Id $ProcessId
if ($p.ProcessName -ne 'self_draw_desktop' -or $p.MainWindowTitle -ne '自绘桌面预览') { throw 'Expected only the dedicated self-draw preview.' }
Add-Type -AssemblyName System.Drawing
if (-not ('DesktopEvidence.Capture' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace DesktopEvidence {
public static class Capture {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int x,y; }
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int left,top,right,bottom; }
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd,out Rect rect);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr hwnd,ref Point point);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hwnd,uint flags);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr window,IntPtr dc);
    [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr dc,int x,int y,int width,int height,IntPtr src,int sx,int sy,uint flags);
    public static bool WindowPixels(IntPtr hwnd, IntPtr destination, int width, int height) {
        var previous=SetThreadDpiAwarenessContext(new IntPtr(-4));
        var source=GetDC(hwnd);
        try { return source!=IntPtr.Zero && BitBlt(destination,0,0,width,height,source,0,0,0x00cc0020); }
        finally { if(source!=IntPtr.Zero) ReleaseDC(hwnd,source); if(previous!=IntPtr.Zero) SetThreadDpiAwarenessContext(previous); }
    }
    public static int[] GetPosition(IntPtr hwnd,int width,int height) {
        var previous=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            Rect rect; Point point=new Point();
            if (!GetClientRect(hwnd,out rect) || !ClientToScreen(hwnd,ref point) || width>rect.right || height>rect.bottom)
                throw new InvalidOperationException("Preview client crop does not fit");
            for(int y=0;y<height;y+=32) for(int x=0;x<width;x+=32) {
                var covering=WindowFromPoint(new Point { x=point.x+x,y=point.y+y });
                if(GetAncestor(covering,2)!=hwnd) throw new InvalidOperationException("Preview crop is occluded; refusing to capture other windows");
            }
            return new[] {point.x,point.y,(int)GetDpiForWindow(hwnd)};
        } finally { if(previous!=IntPtr.Zero) SetThreadDpiAwarenessContext(previous); }
    }
}
}
'@
}
$origin = [DesktopEvidence.Capture]::GetPosition($p.MainWindowHandle,$Width,$Height)
$bitmap = [Drawing.Bitmap]::new($Width,$Height,[Drawing.Imaging.PixelFormat]::Format24bppRgb)
$dc = [Drawing.Graphics]::FromImage($bitmap)
try {
    if ($Mode -eq 'Window') {
        $handle = $dc.GetHdc()
        try { if (-not [DesktopEvidence.Capture]::WindowPixels($p.MainWindowHandle,$handle,$Width,$Height)) { throw 'BitBlt from preview client DC failed.' } }
        finally { $dc.ReleaseHdc($handle) }
    } else { $dc.CopyFromScreen($origin[0],$origin[1],0,0,[Drawing.Size]::new($Width,$Height)) }
    $after = [DesktopEvidence.Capture]::GetPosition($p.MainWindowHandle,$Width,$Height)
    if (($after -join ',') -ne ($origin -join ',')) { throw 'Window moved during capture.' }
    $path = Join-Path $output "$Frame.png"
    $bitmap.Save($path,[Drawing.Imaging.ImageFormat]::Png)
    [ordered]@{file="$Frame.png";width=$Width;height=$Height;dpi=$origin[2];clientOriginScreen=$origin[0..1];capture="visible physical pixels from $Mode, RGB24 PNG; no rescale"} | ConvertTo-Json | Set-Content (Join-Path $output "$Frame.geometry.json")
    $path
} finally { $dc.Dispose(); $bitmap.Dispose() }
