[CmdletBinding()]
param([ValidateSet('before','after')][string]$Phase = 'before')

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$output = Join-Path $project 'test/output/self-draw-desktop'
$null = New-Item -ItemType Directory -Force -Path $output
if (-not ('DesktopEvidence.Native' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
namespace DesktopEvidence {
public static class Native {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int left, top, right, bottom; }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] public struct Font {
        public int height, width, escapement, orientation, weight;
        public byte italic, underline, strikeout, charset, output, clip, quality, pitch;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string face;
    }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] public struct IconMetrics {
        public uint size; public int horizontal, vertical, wrap; public Font font;
    }
    [StructLayout(LayoutKind.Sequential)] public struct ShellState {
        public uint flags, hide, unused; public int sort, direction; public uint version, no, other;
    }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] public struct Monitor {
        public uint size; public Rect monitor, work; public uint flags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string device;
    }
    delegate bool EnumTop(IntPtr hwnd, IntPtr param);
    delegate bool EnumMonitor(IntPtr monitor, IntPtr dc, IntPtr rect, IntPtr param);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumTop fn, IntPtr param);
    [DllImport("user32.dll")] static extern bool EnumDisplayMonitors(IntPtr dc, IntPtr rect, EnumMonitor fn, IntPtr param);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, StringBuilder name, int count);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern bool GetMonitorInfo(IntPtr monitor, ref Monitor info);
    [DllImport("shcore.dll")] static extern int GetDpiForMonitor(IntPtr monitor, int type, out uint x, out uint y);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", EntryPoint="GetWindowLongPtrW")] static extern long GetWindowLongPtr(IntPtr hwnd, int index);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", SetLastError=true)]
    static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam, uint flags, uint time, out UIntPtr result);
    [DllImport("user32.dll", EntryPoint="SystemParametersInfoForDpi")]
    static extern bool SystemParametersInfoForDpi(uint action, uint value, ref IconMetrics data, uint flags, uint dpi);
    [DllImport("shell32.dll")] static extern void SHGetSetSettings(ref ShellState data, uint mask, bool set);
    [DllImport("gdi32.dll", CharSet=CharSet.Unicode)] static extern int GetObject(IntPtr obj, int size, out Font font);
    [DllImport("user32.dll")] static extern uint GetDoubleClickTime();
    [DllImport("user32.dll")] static extern int GetSystemMetricsForDpi(int index, uint dpi);
    static ulong Read(IntPtr hwnd, uint msg, int wParam=0) {
        UIntPtr result;
        if (SendMessageTimeout(hwnd, msg, new IntPtr(wParam), IntPtr.Zero, 2, 500, out result)==IntPtr.Zero)
            throw new InvalidOperationException("Read-only desktop message failed: " + msg.ToString("X"));
        return result.ToUInt64();
    }
    static int[] XY(ulong packed) { return new[] {(int)(packed & 0xFFFF), (int)((packed >> 16) & 0xFFFF)}; }
    static int[] Bounds(Rect rect) { return new[] {rect.left, rect.top, rect.right, rect.bottom}; }
    static object Face(Font font) { return new { face=font.face, height=font.height, weight=font.weight, charset=font.charset, quality=font.quality }; }
    public static object[] GetMonitorMetrics() {
        var monitors=new List<object>();
        EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero, (handle, dc, bounds, _) => {
            var m=new Monitor { size=(uint)Marshal.SizeOf<Monitor>() };
            if (!GetMonitorInfo(handle,ref m)) return true;
            uint x, y; int hr=GetDpiForMonitor(handle,0,out x,out y);
            monitors.Add(new { device=m.device, bounds=Bounds(m.monitor), work=Bounds(m.work), primary=(m.flags&1)!=0, dpi=hr==0 ? new[]{x,y} : null });
            return true;
        }, IntPtr.Zero);
        return monitors.ToArray();
    }
    public static object Measure() {
        var previous=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            var list=IntPtr.Zero;
            EnumWindows((parent, _) => {
                var name=new StringBuilder(256); GetClassName(parent,name,name.Capacity);
                if (name.ToString()!="Progman" && name.ToString()!="WorkerW") return true;
                var view=FindWindowEx(parent,IntPtr.Zero,"SHELLDLL_DefView",null);
                if (view==IntPtr.Zero) return true;
                list=FindWindowEx(view,IntPtr.Zero,"SysListView32",null);
                return list==IntPtr.Zero;
            }, IntPtr.Zero);
            if (list==IntPtr.Zero) throw new InvalidOperationException("Desktop list view not found");
            Rect rect; if (!GetWindowRect(list,out rect)) throw new InvalidOperationException("No desktop list bounds");
            uint pid; GetWindowThreadProcessId(list,out pid);
            uint dpi=GetDpiForWindow(list);
            var metrics=new IconMetrics { size=(uint)Marshal.SizeOf<IconMetrics>() };
            var haveMetrics=SystemParametersInfoForDpi(0x2D,metrics.size,ref metrics,0,dpi);
            var shell=new ShellState(); SHGetSetSettings(ref shell,0x80|0x2,false);
            Font actualFont; var fontHandle=Read(list,0x31);
            var haveActualFont=GetObject(new IntPtr((long)fontHandle),Marshal.SizeOf<Font>(),out actualFont)>0;
            var style=GetWindowLongPtr(list,-16); var ext=Read(list,0x1037);
            return new {
                window=list.ToInt64(), process=pid, bounds=Bounds(rect), dpi, visible=IsWindowVisible(list),
                listCount=Read(list,0x1004), selectedCount=Read(list,0x1032),
                style, extendedStyle=ext, textColorBgr=Read(list,0x1023), backColorBgr=Read(list,0x1000), textBackgroundBgr=Read(list,0x1025),
                view=Read(list,0x108F), largeItemSpacingPx=XY(Read(list,0x1033)),
                listAutoArrange=(style&0x100)!=0, listSnapToGrid=(ext&0x80000)!=0, listLabelTip=(ext&0x4000)!=0,
                listCheckBoxes=(ext&0x4)!=0, listAutoCheckSelect=(ext&0x08000000)!=0, listTransparentShadowText=(ext&0x00800000)!=0,
                listOneClickActivate=(ext&0x40)!=0, listTwoClickActivate=(ext&0x80)!=0,
                shellDoubleClickToOpen=(shell.flags&0x20)!=0, shellShowsExtensions=(shell.flags&0x2)!=0,
                nativeFont=haveActualFont ? Face(actualFont) : null, fontHandle,
                systemIconMetrics=haveMetrics ? new { metrics.horizontal, metrics.vertical, wraps=metrics.wrap!=0, font=Face(metrics.font) } : null,
                doubleClickMs=GetDoubleClickTime(), doubleClickPx=new[]{GetSystemMetricsForDpi(36,dpi),GetSystemMetricsForDpi(37,dpi)},
                dragThresholdPx=new[]{GetSystemMetricsForDpi(68,dpi),GetSystemMetricsForDpi(69,dpi)}, monitors=GetMonitorMetrics()
            };
        } finally { if(previous!=IntPtr.Zero) SetThreadDpiAwarenessContext(previous); }
    }
}
}
'@
}
$build = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
$settings = Get-ItemProperty -LiteralPath 'HKCU:\Control Panel\Desktop\WindowMetrics'
$result = [ordered]@{
    scope = 'Read-only scalar Win32 messages and read-only Shell/system settings; no desktop input.'
    windows = [ordered]@{ product=$build.ProductName; release=$build.DisplayVersion; build="$($build.CurrentBuildNumber).$($build.UBR)" }
    registrySpacingTwips = @([int]$settings.IconSpacing, [int]$settings.IconVerticalSpacing)
    measurement = [DesktopEvidence.Native]::Measure()
}
$result | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath (Join-Path $output "real-desktop-$Phase.json") -Encoding utf8
$result | ConvertTo-Json -Depth 7
