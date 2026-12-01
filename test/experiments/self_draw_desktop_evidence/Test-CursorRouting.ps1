[CmdletBinding()]
param()

$ErrorActionPreference='Stop'
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$out=Join-Path $project 'test/output/self-draw-desktop/cursor-drag-check'
$null=New-Item -ItemType Directory -Force -Path $out
if (-not ('DesktopEvidence.CursorRouting' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
namespace DesktopEvidence {
public static class CursorRouting {
    delegate IntPtr Procedure(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] struct WindowClass {
        public uint style; public Procedure proc; public int classExtra,windowExtra;
        public IntPtr instance,icon,cursor,background;
        public string menu,name;
    }
    [StructLayout(LayoutKind.Sequential)] struct Point { public int x,y; }
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode)] static extern IntPtr GetModuleHandle(string label);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateDesktop(string name,IntPtr device,IntPtr mode,uint flags,uint access,IntPtr sec);
    [DllImport("user32.dll",SetLastError=true)] static extern bool SetThreadDesktop(IntPtr desktop);
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint thread);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint desiredAccess);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr obj,int index, StringBuilder text,uint size,out uint needed);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern uint RegisterClass(ref WindowClass descriptor);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool UnregisterClass(string name,IntPtr module);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateWindowEx(uint ex,string cls,string title,uint style,int x,int y,int w,int h,IntPtr parent,IntPtr menu,IntPtr instance,IntPtr data);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr hwnd);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr DefWindowProc(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr LoadCursor(IntPtr module,IntPtr id);
    [DllImport("user32.dll")] static extern IntPtr GetCursor();
    [DllImport("user32.dll")] static extern IntPtr SetCursor(IntPtr cursor);
    [DllImport("user32.dll")] static extern bool SetLayeredWindowAttributes(IntPtr hwnd,uint chromaKey,byte alpha,uint flags);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32.dll")] static extern IntPtr GetTopWindow(IntPtr parent);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out Point p);

    static string DesktopName(IntPtr desktop) {
        uint size; var name = new StringBuilder(260);
        if (!GetUserObjectInformation(desktop,2,name,520,out size)) throw new Win32Exception();
        return name.ToString();
    }
    static object CursorCase(IntPtr window, IntPtr arrow, IntPtr cross, string name) {
        SetCursor(cross);
        bool held = GetCursor() == cross;
        IntPtr result = SendMessage(window,0x20,window,new IntPtr((0x200 << 16) | 1)); // WM_SETCURSOR, HTCLIENT, WM_MOUSEMOVE
        IntPtr current=GetCursor();
        return new { name, test_cursor_was_set=held, after_is_arrow=current==arrow, after_is_test_cross=current==cross, handled=result.ToInt64() };
    }
    public static object Measure() {
        object result = null; Exception failure = null;
        Point realBefore,realAfter;
        GetCursorPos(out realBefore);
        var t = new Thread(() => {
            IntPtr old=GetThreadDesktop(GetCurrentThreadId());
            IntPtr test=IntPtr.Zero, input=IntPtr.Zero;
            var processes=new List<IntPtr>();
            var classes=new List<string>();
            var delegates=new List<Procedure>();
            IntPtr module=GetModuleHandle(null);
            try {
                string name="DesktopEvidence.Cursor."+Guid.NewGuid().ToString("N");
                // No DESKTOP_SWITCHDESKTOP; never make a test desktop the input desktop.
                input=OpenInputDesktop(0,false,1);
                if(input==IntPtr.Zero) throw new Win32Exception();
                string actual=DesktopName(input);
                test=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x00cf,IntPtr.Zero);
                if(test==IntPtr.Zero || !SetThreadDesktop(test) || DesktopName(GetThreadDesktop(GetCurrentThreadId()))==actual) throw new Win32Exception();
                IntPtr arrow=LoadCursor(IntPtr.Zero,new IntPtr(32512));
                IntPtr cross=LoadCursor(IntPtr.Zero,new IntPtr(32515));
                if(arrow==IntPtr.Zero || cross==IntPtr.Zero || arrow==cross) throw new Win32Exception();
                Func<string,IntPtr,Procedure,IntPtr,uint,uint,IntPtr> add=(suffix,cur,proc,parent,style,ex)=>{
                    string cls="CursorRouting."+suffix+"."+Guid.NewGuid().ToString("N");
                    delegates.Add(proc);
                    var wc=new WindowClass {name=cls,proc=proc,instance=module,cursor=cur,background=new IntPtr(6)};
                    if(RegisterClass(ref wc)==0) throw new Win32Exception();
                    classes.Add(cls);
                    var w=CreateWindowEx(ex|0x08000000,cls,"Owned diagnostics",style,parent==IntPtr.Zero?350:0,parent==IntPtr.Zero?260:0,350,240,parent,IntPtr.Zero,module,IntPtr.Zero);
                    if(w==IntPtr.Zero) throw new Win32Exception();
                    processes.Add(w);
                    return w;
                };
                Procedure def=(hwnd,msg,w,l)=>DefWindowProc(hwnd,msg,w,l);
                Procedure preserve=(hwnd,msg,w,l)=>msg==0x20 && (l.ToInt64()&65535)==1 ? new IntPtr(1) : DefWindowProc(hwnd,msg,w,l);
                IntPtr host=add("parent",IntPtr.Zero,def,IntPtr.Zero,0x90000000,0);
                IntPtr fixedArrow=add("fixed",arrow,def,host,0x50000000,0);
                IntPtr none=add("null",IntPtr.Zero,def,host,0x50000000,0);
                IntPtr pass=add("preserve",arrow,preserve,host,0x50000000,0);
                var cases=new []{ CursorCase(fixedArrow,arrow,cross,"class_arrow_default"), CursorCase(none,arrow,cross,"null_class_default"),CursorCase(pass,arrow,cross,"explicit_client_preserve") };
                IntPtr overlay=add("topmost_pass_through",IntPtr.Zero,def,IntPtr.Zero,0x90000000,0x00080028); // layered, transparent, topmost
                bool layered=SetLayeredWindowAttributes(overlay,0,192,2);
                IntPtr hit=WindowFromPoint(new Point{x=425,y=320});
                result=new {
                    private_desktop=true, input_desktop_switched=false, cursor_tests=cases,
                    topmost_is_overlay=GetTopWindow(IntPtr.Zero)==overlay,
                    layered_alpha_acknowledged=layered,
                    hit_is_overlay=hit==overlay,
                    hit_is_own_parent_or_child=hit==host||hit==fixedArrow||hit==none||hit==pass,
                    hit_available=hit!=IntPtr.Zero
                };
            } catch(Exception e) {failure=e;}
            finally {
                for(int i=processes.Count-1;i>=0;i--) DestroyWindow(processes[i]);
                foreach (string cls in classes) UnregisterClass(cls,module);
                GC.KeepAlive(delegates);
                if(old!=IntPtr.Zero) SetThreadDesktop(old);
                if(test!=IntPtr.Zero) CloseDesktop(test);
                if(input!=IntPtr.Zero) CloseDesktop(input);
            }
        });
        t.Start();t.Join();
        if(failure!=null) throw failure;
        GetCursorPos(out realAfter);
        return new { evidence=result, caller_cursor_same_in_before_after_read=realBefore.x==realAfter.x&&realBefore.y==realAfter.y };
    }
}
}
'@
}
$report=[DesktopEvidence.CursorRouting]::Measure()
$report | ConvertTo-Json -Depth 8 | Tee-Object -FilePath (Join-Path $out 'cursor-routing.json')
$fixed=$report.evidence.cursor_tests | Where-Object name -CEQ 'class_arrow_default'
$nullClass=$report.evidence.cursor_tests | Where-Object name -CEQ 'null_class_default'
if(!$fixed.test_cursor_was_set -or !$fixed.after_is_arrow -or !$nullClass.test_cursor_was_set -or !$nullClass.after_is_test_cross) {
    throw 'Isolated fixed and null class cursor routing did not match the expected comparison.'
}
