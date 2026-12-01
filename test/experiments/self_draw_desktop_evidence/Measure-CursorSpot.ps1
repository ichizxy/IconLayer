[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[a-z][a-z0-9-]+$')][string]$Phase,
    [Parameter(Mandatory)][ValidateSet('SysListView32','DesktopOrganizer.SelfDrawDesktop.Layer.v1')][string]$ExpectedClass,
    [Parameter(Mandatory)][int]$AnimationProcessId,
    [int[]]$ExpectedPoint,
    [switch]$RefreshCursorMessage
)
$ErrorActionPreference='Stop'
if ($RefreshCursorMessage -and $ExpectedClass -ne 'DesktopOrganizer.SelfDrawDesktop.Layer.v1') {
    throw 'The optional WM_SETCURSOR stimulus is only for the new self-owned desktop layer.'
}
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$out=Join-Path $project 'test/output/self-draw-desktop/cursor-drag-check'
$layoutFile=Join-Path $out 'current-native-layout.json'
$layout=Get-Content -LiteralPath $layoutFile -Raw|ConvertFrom-Json
if (-not ('DesktopEvidence.CursorSpot' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
namespace DesktopEvidence {
public static class CursorSpot {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int x,y; }
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int left,top,right,bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct Cursor {
        public uint size,flags; public IntPtr handle; public Point screen;
    }
    [StructLayout(LayoutKind.Sequential)] struct IconInfo {
        public int isIcon; public uint xHotspot,yHotspot; public IntPtr mask,color;
    }
    [StructLayout(LayoutKind.Sequential)] struct BitmapInfo {
        public int type,width,height,stride; public ushort planes,bits; public IntPtr pixels;
    }
    delegate bool WindowCallback(IntPtr w,IntPtr ignored);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr v);
    [DllImport("user32.dll")] static extern bool GetCursorInfo(ref Cursor value);
    [DllImport("user32.dll")] static extern bool GetIconInfo(IntPtr icon,out IconInfo bits);
    [DllImport("gdi32.dll",CharSet=CharSet.Unicode)] static extern int GetObject(IntPtr objectId,int size,out BitmapInfo data);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr objectId);
    [DllImport("user32.dll")] static extern bool DrawIconEx(IntPtr hdc,int x,int y,IntPtr icon,int width,int height,uint frame,IntPtr brush,uint flags);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr w,StringBuilder name,int length);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w,out uint pid);
    [DllImport("user32.dll")] static extern bool EnumWindows(WindowCallback fn,IntPtr arg);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd,out Rect r);
    [DllImport("user32.dll",EntryPoint="GetWindowLongPtrW")] static extern long GetWindowLongPtr(IntPtr hwnd,int idx);
    [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW")] static extern IntPtr SendMessageTimeout(IntPtr hwnd,uint msg,IntPtr w,IntPtr l,uint flags,uint timeout,out UIntPtr result);
    static string Name(IntPtr hwnd) { var s=new StringBuilder(256);GetClassName(hwnd,s,256);return s.ToString(); }
    public static Cursor Current() {
        var old=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            var c=new Cursor {size=(uint)Marshal.SizeOf(typeof(Cursor))};
            if(!GetCursorInfo(ref c))throw new InvalidOperationException("GetCursorInfo failed");
            return c;
        } finally {if(old!=IntPtr.Zero)SetThreadDpiAwarenessContext(old);}
    }
    public static long VerifyHit(int x,int y,int radius,string expected) {
        var old=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            var hwnd=WindowFromPoint(new Point{x=x,y=y});
            if(hwnd==IntPtr.Zero || Name(hwnd)!=expected)throw new InvalidOperationException("Cursor is not over the intended desktop layer: " + Name(hwnd));
            for(int dy=-radius;dy<=radius;dy+=8)for(int dx=-radius;dx<=radius;dx+=8) {
                if(WindowFromPoint(new Point{x=x+dx,y=y+dy})!=hwnd)throw new InvalidOperationException("A different window intersects the cursor crop");
            }
            return hwnd.ToInt64();
        } finally {if(old!=IntPtr.Zero)SetThreadDpiAwarenessContext(old);}
    }
    public static void Refresh(long id) {
        var hwnd=new IntPtr(id);
        UIntPtr reply;
        if(SendMessageTimeout(hwnd,0x20,hwnd,new IntPtr((0x200<<16)|1),2,400,out reply)==IntPtr.Zero)
            throw new InvalidOperationException("Target desktop WM_SETCURSOR failed");
    }
    public static int[] Draw(Cursor c,IntPtr dc) {
        if(c.handle==IntPtr.Zero)return null;
        IconInfo icon;
        if(!GetIconInfo(c.handle,out icon))return null;
        try {
            BitmapInfo bmp;
            var obj=icon.color!=IntPtr.Zero ? icon.color : icon.mask;
            if(GetObject(obj,Marshal.SizeOf(typeof(BitmapInfo)),out bmp)==0)return null;
            int h=icon.color!=IntPtr.Zero ? bmp.height : bmp.height/2;
            if(bmp.width<1||h<1||bmp.width>176||h>176)return null;
            if(!DrawIconEx(dc,0,0,c.handle,bmp.width,h,0,IntPtr.Zero,3))return null;
            return new[]{bmp.width,h,(int)icon.xHotspot,(int)icon.yHotspot};
        } finally {
            if(icon.mask!=IntPtr.Zero)DeleteObject(icon.mask);
            if(icon.color!=IntPtr.Zero)DeleteObject(icon.color);
        }
    }
    public static object[] Animation(uint pid,int x,int y) {
        var old=SetThreadDpiAwarenessContext(new IntPtr(-4));
        var rows=new List<object>();
        try {
            EnumWindows((h,_)=>{
                uint found;GetWindowThreadProcessId(h,out found);
                if(found!=pid || !IsWindowVisible(h))return true;
                Rect r;if(!GetWindowRect(h,out r)) return true;
                var ex=GetWindowLongPtr(h,-20);
                rows.Add(new {hwnd=h.ToInt64(),className=Name(h),around_pointer=x>=r.left&&x<r.right&&y>=r.top&&y<r.bottom,relative_rect=new[]{r.left-x,r.top-y,r.right-x,r.bottom-y},layered=(ex&0x80000)!=0,transparent=(ex&0x20)!=0,topmost=(ex&8)!=0});
                return true;
            },IntPtr.Zero);
            return rows.ToArray();
        } finally {if(old!=IntPtr.Zero)SetThreadDpiAwarenessContext(old);}
    }
}
}
'@
}
$radius=32
$start=[DesktopEvidence.CursorSpot]::Current()
$x=$start.screen.x; $y=$start.screen.y
if ($ExpectedPoint -and ($ExpectedPoint.Count -ne 2 -or $x -ne $ExpectedPoint[0] -or $y -ne $ExpectedPoint[1])) {throw 'Cursor is no longer at the saved comparison point.'}
# Leave a cell-and-label margin beyond the crop: the capture must not show
# a private icon or the selected label of a neighboring native item.
foreach($p in $layout.screen_positions){
    if ($p[0]-30 -lt $x+$radius -and $p[0]+125 -gt $x-$radius -and $p[1]-8 -lt $y+$radius -and $p[1]+235 -gt $y-$radius) {throw 'The cursor crop is too near an existing item.'}
}
$hit=[DesktopEvidence.CursorSpot]::VerifyHit($x,$y,$radius,$ExpectedClass)
if ($RefreshCursorMessage) {[DesktopEvidence.CursorSpot]::Refresh($hit)}
Add-Type -AssemblyName System.Drawing
$hint=[DesktopEvidence.CursorSpot]::Current()
$crop=[Drawing.Bitmap]::new(($radius*2+1),($radius*2+1),[Drawing.Imaging.PixelFormat]::Format24bppRgb)
$bg=[Drawing.Graphics]::FromImage($crop)
$picture=[Drawing.Bitmap]::new(176,176,[Drawing.Imaging.PixelFormat]::Format24bppRgb)
$drawing=[Drawing.Graphics]::FromImage($picture)
try {
    $bg.CopyFromScreen($x-$radius,$y-$radius,0,0,$crop.Size)
    if ([DesktopEvidence.CursorSpot]::VerifyHit($x,$y,$radius,$ExpectedClass) -ne $hit) {throw 'The hit target changed during capture.'}
    $end=[DesktopEvidence.CursorSpot]::Current()
    if($x -ne $end.screen.x -or $y -ne $end.screen.y){throw 'Cursor moved during capture.'}
    $crop.Save((Join-Path $out "$Phase-overlay.png"),[Drawing.Imaging.ImageFormat]::Png)
    $drawing.Clear([Drawing.Color]::FromArgb(42,49,61))
    $dc=$drawing.GetHdc()
    try {$size=[DesktopEvidence.CursorSpot]::Draw($hint,$dc)}finally{$drawing.ReleaseHdc($dc)}
    if($size){
        $frame=$picture.Clone([Drawing.Rectangle]::new(0,0,$size[0],$size[1]),$picture.PixelFormat)
        try {$frame.Save((Join-Path $out "$Phase-cursor.png"),[Drawing.Imaging.ImageFormat]::Png)}finally{$frame.Dispose()}
    }
    $row=[ordered]@{phase=$Phase;point=@($x,$y);desktop_hit_class=$ExpectedClass;desktop_hit_hwnd=$hit;active_cursor_handle=$hint.handle.ToInt64();active_cursor_flags=$hint.flags;cursor_shape_bounds_and_hotspot=$size;cursor_handle_stable_during_capture=($hint.handle -eq $end.handle);animation_windows=[DesktopEvidence.CursorSpot]::Animation($AnimationProcessId,$x,$y);requested_wm_setcursor=$RefreshCursorMessage.IsPresent;overlay_pixel_crop_has_no_added_cursor=$true}
    $row|ConvertTo-Json -Depth 8|Tee-Object -FilePath (Join-Path $out "$Phase.json")
} finally {$bg.Dispose();$crop.Dispose();$drawing.Dispose();$picture.Dispose()}
