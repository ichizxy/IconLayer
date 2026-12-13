// Directed black-box test of this one consented product session's tray owner.
// No physical pointer injection, foreign window actions, or foreground forcing.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
namespace DesktopDrawingEvidence {
public static class TrayRestoreProbe {
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int L,T,R,B; }
    [StructLayout(LayoutKind.Sequential)] struct Item {public uint Size;public IntPtr Window;public uint Uid;public Guid Guid;}
    [StructLayout(LayoutKind.Sequential)] struct MenuBar {public uint Size;public Rect Bounds;public IntPtr Menu,Popup;public uint Focus;}
    delegate bool Scan(IntPtr window,IntPtr arg);
    [DllImport("user32.dll")] static extern bool EnumWindows(Scan cb,IntPtr arg);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint process);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd,StringBuilder text,int max);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd,out Rect rect);
    [DllImport("user32.dll")] static extern IntPtr GetShellWindow();
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool PostMessage(IntPtr hwnd,uint message,IntPtr w,IntPtr l);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern bool GetMenuBarInfo(IntPtr hwnd,int object_id,int item,ref MenuBar info);
    [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll")] static extern uint GetMenuItemID(IntPtr menu,int index);
    [DllImport("user32.dll")] static extern uint GetMenuState(IntPtr menu,uint item,uint flags);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetMenuString(IntPtr menu,uint item,StringBuilder text,int count,uint flags);
    [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref Item item,out Rect rect);
    static string Class(IntPtr w){var t=new StringBuilder(192);GetClassName(w,t,192);return t.ToString();}
    static uint Pid(IntPtr w){uint p;GetWindowThreadProcessId(w,out p);return p;}
    static IntPtr Find(uint pid,string cls,bool visible) {
        var found=new List<IntPtr>();
        EnumWindows((h,l)=>{if(Pid(h)==pid&&Class(h)==cls&&(!visible||IsWindowVisible(h)))found.Add(h);return true;},IntPtr.Zero);
        if(found.Count>1)throw new InvalidOperationException("Ambiguous window "+cls);
        return found.Count==1?found[0]:IntPtr.Zero;
    }
    static void Post(uint pid,IntPtr hwnd,uint message,int wp,int lp=0) {
        if(hwnd==IntPtr.Zero||Pid(hwnd)!=pid)throw new InvalidOperationException("Candidate window identity changed");
        if(!PostMessage(hwnd,message,new IntPtr(wp),new IntPtr(lp)))throw new Win32Exception();
    }
    static T Wait<T>(Func<T> read,Func<T,bool> test,string label,int ms=4000){
        var timer=Stopwatch.StartNew();
        do{T v=read();if(test(v))return v;Thread.Sleep(20);}while(timer.ElapsedMilliseconds<ms);
        throw new TimeoutException(label);
    }
    static (IntPtr,string) Menu(uint pid,IntPtr owner,int packed) {
        if(Find(pid,"#32768",true)!=IntPtr.Zero)throw new InvalidOperationException("A candidate popup is already open.");
        Post(pid,owner,0x8051,packed,(1<<16)|0x007b);
        IntPtr popup=Wait(()=>Find(pid,"#32768",true),w=>w!=IntPtr.Zero,"tray native menu did not appear");
        var info=new MenuBar{Size=(uint)Marshal.SizeOf<MenuBar>()};
        if(!GetMenuBarInfo(popup,-4,0,ref info)||GetMenuItemCount(info.Menu)!=1||
            GetMenuItemID(info.Menu,0)!=1||(GetMenuState(info.Menu,0,0x400)&3)!=0){
            Post(pid,popup,0x100,0x1b);
            throw new InvalidOperationException("Candidate menu is not the expected sole enabled restore command.");
        }
        var text=new StringBuilder(192);
        GetMenuString(info.Menu,0,text,192,0x400);
        if(text.ToString().Replace("&","")!="恢复原生桌面并退出"){
            Post(pid,popup,0x100,0x1b);
            throw new InvalidOperationException("Unexpected restore menu text.");
        }
        return (popup,text.ToString());
    }
    public static object Check(int subject,int fallbackX,int fallbackY) {
        uint pid=(uint)subject;
        const string controller="DesktopOrganizer.DesktopDrawing.Control.v1";
        var dpi=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            using(var process=Process.GetProcessById(subject)) {
                IntPtr owner=Find(pid,controller,false);
                if(owner==IntPtr.Zero)throw new InvalidOperationException("No candidate tray owner.");
                var id=new Item{Size=(uint)Marshal.SizeOf<Item>(),Window=owner,Uid=1};
                Rect rect; int before=Shell_NotifyIconGetRect(ref id,out rect);
                int x=(rect.L+rect.R)/2,y=(rect.T+rect.B)/2;
                if(before!=0) {
                    Rect taskbar; IntPtr taskbarWindow=Find(Pid(GetShellWindow()),"Shell_TrayWnd",true);
                    if(taskbarWindow==IntPtr.Zero||!GetWindowRect(taskbarWindow,out taskbar)||
                       fallbackX<taskbar.L||fallbackX>=taskbar.R||fallbackY<taskbar.T||fallbackY>=taskbar.B)
                        throw new InvalidOperationException("No verified Shell tray anchor.");
                    x=fallbackX;y=fallbackY;
                }
                int point=(x&0xffff)|((y&0xffff)<<16);
                var first=Menu(pid,owner,point);
                Post(pid,first.Item1,0x100,0x1b); // Escape scoped to this modal popup.
                Wait(()=>Find(pid,"#32768",true),w=>w==IntPtr.Zero,"Esc did not dismiss the candidate menu");
                Rect parked;
                bool preserved=!process.HasExited&&Find(pid,controller,false)==owner&&
                    (before!=0||Shell_NotifyIconGetRect(ref id,out parked)==0);
                if(!preserved)throw new InvalidOperationException("Cancelling the tray menu changed its session.");
                var second=Menu(pid,owner,point);
                try {
                    // There is exactly one enabled command, with verified ID and caption.
                    Post(pid,second.Item1,0x100,0x28); // Down onto the known single row
                    Post(pid,second.Item1,0x100,0x0d); // Enter on that native menu
                    if(!process.WaitForExit(7000))throw new TimeoutException("The confirmed restore menu command did not stop the app.");
                } finally {
                    if(!process.HasExited) {
                        IntPtr open=Find(pid,"#32768",true);
                        if(open!=IntPtr.Zero)Post(pid,open,0x100,0x1b);
                    }
                }
                Rect removed;
                int hr=Shell_NotifyIconGetRect(ref id,out removed);
                return new { owner=owner.ToInt64(),pid,icon_uid=1,screen_anchor=new[]{x,y},
                    input="directed WM_CONTEXTMENU tray callback; directed Win32 menu keys, not physical mouse",
                    native_menu_text=second.Item2,menu_item=1,escape_preserved_session=preserved,
                    anchor_source=before==0?"Shell icon rectangle":"validated prior anchor inside the real taskbar",
                    current_tray_query_hr="0x"+unchecked((uint)before).ToString("X8"),
                    exited=process.HasExited,tray_owner_gone=Find(pid,controller,false)==IntPtr.Zero,
                    tray_removed_by_rect=before==0&&hr!=0,
                    old_tray_query_hr="0x"+unchecked((uint)hr).ToString("X8") };
            }
        }finally{if(dpi!=IntPtr.Zero)SetThreadDpiAwarenessContext(dpi);}
    }
}
}
