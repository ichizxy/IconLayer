[CmdletBinding()]
param(
    [Parameter(Mandatory)][int]$ProcessId,
    [Parameter(Mandatory)][string]$Executable,
    [ValidatePattern('^[a-z][a-z0-9-]+$')][string]$Phase='state'
)
$ErrorActionPreference='Stop'
$repo=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$out=Join-Path $repo 'test/output/desktop-drawing/live-first'
$expected=(Resolve-Path -LiteralPath $Executable).ProviderPath
$process=Get-Process -Id $ProcessId
if (![string]::Equals($process.Path,$expected,[StringComparison]::OrdinalIgnoreCase)) {
    throw 'The process does not belong to the specified build.'
}
$null=New-Item -ItemType Directory -Force -Path $out
if (!('DesktopDrawingEvidence.LiveState' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
namespace DesktopDrawingEvidence {
public static class LiveState {
    [StructLayout(LayoutKind.Sequential)] struct Rect {
        public int L,T,R,B;
        public int[] Grid() { return new[] {L,T,R,B}; }
        public bool Equals(Rect other) {return L==other.L && T==other.T && R==other.R && B==other.B;}
    }
    [StructLayout(LayoutKind.Sequential)] struct Monitor {
        public uint Size;
        public Rect Screen,Work;
        public uint Flags;
    }
    [StructLayout(LayoutKind.Sequential)] struct NotifyId {
        public uint Size;
        public IntPtr Hwnd;
        public uint Uid;
        public Guid Guid;
    }
    delegate bool Enumerate(IntPtr hwnd,IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Enumerate call,IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr hwnd,Enumerate call,IntPtr data);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd,StringBuilder text,int size);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
    [DllImport("user32.dll")] static extern IntPtr GetShellWindow();
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll",EntryPoint="GetWindowLongPtrW")] static extern IntPtr GetWindowLongPtr(IntPtr hwnd,int index);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd,out Rect rect);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr hwnd,uint flags);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool GetMonitorInfo(IntPtr monitor,ref Monitor info);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr hwnd,uint message,UIntPtr w,IntPtr l,uint flags,uint ms,out UIntPtr result);
    [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref NotifyId id,out Rect bounds);

    static uint Pid(IntPtr window) { uint id; GetWindowThreadProcessId(window,out id); return id; }
    static string Class(IntPtr window) { var s=new StringBuilder(192); GetClassName(window,s,s.Capacity); return s.ToString(); }
    static bool RawVisible(IntPtr window) { return (GetWindowLongPtr(window,-16).ToInt64() & 0x10000000) != 0; }
    static List<IntPtr> Scan(uint process,string name) {
        var result=new List<IntPtr>();
        Enumerate item=(window,l)=>{if(Pid(window)==process && Class(window)==name) result.Add(window); return true;};
        Enumerate root=(window,l)=>{item(window,l); EnumChildWindows(window,item,l); return true;};
        EnumWindows(root,IntPtr.Zero);
        GC.KeepAlive(item);
        return result;
    }

    public static object Snapshot(uint process) {
        const string def="SHELLDLL_DefView";
        var original=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            uint explorer=Pid(GetShellWindow());
            if(explorer==0) throw new InvalidOperationException("No active shell window.");
            var lists=new List<object>();
            var rawLists=Scan(explorer,"SysListView32");
            rawLists.RemoveAll(window=>Class(GetParent(window))!=def);
            foreach(var window in rawLists) {
                UIntPtr count;
                bool responsive=SendMessageTimeout(window,0x1004,UIntPtr.Zero,IntPtr.Zero,2,500,out count)!=IntPtr.Zero;
                lists.Add(new { hwnd=window.ToInt64(),parent=GetParent(window).ToInt64(),raw_visible=RawVisible(window),
                    screen_visible=IsWindowVisible(window),items=responsive?(long?)count.ToUInt64():null });
            }
            var layers=new List<object>();
            foreach(var window in Scan(process,"DesktopOrganizer.SelfDrawDesktop.Layer.v1")) {
                IntPtr parent=GetParent(window);
                Rect rect;
                bool hasRect=GetWindowRect(window,out rect);
                var mon=new Monitor{Size=(uint)Marshal.SizeOf<Monitor>()};
                bool hasMonitor=GetMonitorInfo(MonitorFromWindow(window,2),ref mon);
                int nativeSiblings=rawLists.FindAll(list=>GetParent(list)==parent).Count;
                layers.Add(new { hwnd=window.ToInt64(),parent=parent.ToInt64(),parent_class=Class(parent),
                    parent_belongs_to_active_explorer=Pid(parent)==explorer,native_list_siblings=nativeSiblings,
                    raw_visible=RawVisible(window),screen_visible=IsWindowVisible(window),dpi=GetDpiForWindow(window),
                    bounds=hasRect?rect.Grid():null,monitor_work=hasMonitor?mon.Work.Grid():null,
                    covers_exact_monitor_work=hasRect && hasMonitor && rect.Equals(mon.Work) });
            }
            var owners=Scan(process,"DesktopOrganizer.DesktopDrawing.Control.v1");
            object tray=null;
            if(owners.Count==1) {
                IntPtr owner=owners[0];
                var id=new NotifyId{Size=(uint)Marshal.SizeOf<NotifyId>(),Hwnd=owner,Uid=1};
                Rect r;
                int hr=Shell_NotifyIconGetRect(ref id,out r);
                tray=new { owner=owner.ToInt64(),uID=1,hr="0x"+unchecked((uint)hr).ToString("X8"),
                    explorer_returned_rect=hr==0, rect=hr==0?r.Grid():null, owner_visible=IsWindowVisible(owner) };
            }
            IntPtr fg=GetForegroundWindow();
            return new { pid=process,explorer_pid=explorer, tray_owner_count=owners.Count, tray,
                native_lists=lists,layers,
                foreground_is_shell=Pid(fg)==explorer,foreground_is_subject=Pid(fg)==process };
        } finally { if(original!=IntPtr.Zero) SetThreadDpiAwarenessContext(original); }
    }
}
}
'@
}
$result=[DesktopDrawingEvidence.LiveState]::Snapshot([uint32]$ProcessId)
$result | ConvertTo-Json -Depth 9 | Tee-Object -FilePath (Join-Path $out "$Phase.json")
