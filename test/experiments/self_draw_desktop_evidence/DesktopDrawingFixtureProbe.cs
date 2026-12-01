// Black-box Win32 integration probe for a disposable preview.  The process
// and the driver create their windows on a separate, never-input Desktop.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Threading;

namespace DesktopDrawingEvidence {
public static class FixtureProbe {
    [StructLayout(LayoutKind.Sequential)] struct Point { public int X,Y; public Point(int x,int y){X=x;Y=y;} }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int L,T,R,B; public int[] Array(){return new[]{L,T,R,B};} }
    [StructLayout(LayoutKind.Sequential)] struct Gui {
        public uint Size,Flags;
        public IntPtr Active,Focus,Capture,MenuOwner,MoveSize,Caret;
        public Rect CaretRect;
    }
    [StructLayout(LayoutKind.Sequential)] struct MenuBar {
        public uint Size;
        public Rect Bounds;
        public IntPtr Menu,Popup;
        public uint Focus;
    }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct Startup {
        public uint Size;
        public string Reserved,Desktop,Title;
        public uint X,Y,XSize,YSize,XChars,YChars,Fill,Flags;
        public ushort Show,ReservedBytes;
        public IntPtr Reserved2,Input,Output,Error;
    }
    [StructLayout(LayoutKind.Sequential)] struct ProcessInfo { public IntPtr Process,Thread; public uint Pid,Tid; }
    [StructLayout(LayoutKind.Sequential)] struct DIB {
        public uint Size; public int Width,Height; public ushort Planes,Bits;
        public uint Compression,Image; public int XPels,YPels; public uint Used,Important,Color;
    }
    delegate bool Enumerate(IntPtr hwnd, IntPtr arg);
    [DllImport("user32.dll",SetLastError=true,CharSet=CharSet.Unicode)] static extern IntPtr CreateDesktop(string label,IntPtr reserved,IntPtr mode,uint flags,uint access,IntPtr sec);
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("user32.dll",SetLastError=true)] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
    [DllImport("user32.dll",SetLastError=true)] static extern bool SetThreadDesktop(IntPtr desktop);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr desk,int index,StringBuilder text,uint len,out uint needed);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern bool EnumDesktopWindows(IntPtr desktop,Enumerate enumerate,IntPtr arg);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd,StringBuilder text,int size);
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread,ref Gui info);
    [DllImport("user32.dll")] static extern bool GetMenuBarInfo(IntPtr window,int objectId,int item,ref MenuBar bar);
    [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll")] static extern IntPtr GetSubMenu(IntPtr menu,int item);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetMenuString(IntPtr menu,uint item,StringBuilder text,int count,uint flags);
    [DllImport("user32.dll")] static extern uint GetMenuState(IntPtr menu,uint item,uint flags);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd,out Rect rect);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd,out Rect rect);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool PostMessage(IntPtr hwnd,uint message,IntPtr wp,IntPtr lp);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr hwnd,uint message,IntPtr wp,IntPtr lp,uint flags,uint timeout,out IntPtr result);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr hwnd,IntPtr dc,uint flags);
    [DllImport("user32.dll")] static extern bool DrawIconEx(IntPtr dc,int x,int y,IntPtr icon,int cx,int cy,uint frame,IntPtr brush,uint flags);
    [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] static extern IntPtr CreateDIBSection(IntPtr dc,ref DIB info,uint colors,out IntPtr bits,IntPtr section,uint offset);
    [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc,IntPtr obj);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr value);
    [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
    [DllImport("gdi32.dll")] static extern bool GdiFlush();
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll",SetLastError=true,CharSet=CharSet.Unicode)]
    static extern bool CreateProcess(string executable,StringBuilder command,IntPtr sec,IntPtr threadSec,bool inherit,uint flags,IntPtr env,string cwd,ref Startup ui,out ProcessInfo process);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr handle,uint wait);
    [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr handle,out uint code);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetHandleInformation(IntPtr handle,uint mask,uint flags);

    static string DesktopName(IntPtr desktop) {
        var text=new StringBuilder(260); uint required;
        if(desktop==IntPtr.Zero || !GetUserObjectInformation(desktop,2,text,520,out required)) throw new Win32Exception();
        return text.ToString();
    }
    static string ClassOf(IntPtr window) {var text=new StringBuilder(160);GetClassName(window,text,160);return text.ToString();}
    static List<IntPtr> Find(IntPtr desktop,uint pid,string cls) {
        var result=new List<IntPtr>();
        EnumDesktopWindows(desktop,(w,l)=>{
            uint owner; GetWindowThreadProcessId(w,out owner);
            if(owner==pid && ClassOf(w)==cls) result.Add(w);
            return true;
        },IntPtr.Zero);
        return result;
    }
    static IntPtr Unique(IntPtr desktop,uint pid,string cls) {
        var rows=Find(desktop,pid,cls);
        if(rows.Count>1)throw new InvalidOperationException("Ambiguous owned window class "+cls);
        return rows.Count==1?rows[0]:IntPtr.Zero;
    }
    static T Wait<T>(Func<T> get,Func<T,bool> condition,string reason,int timeout=5000) {
        var watch=Stopwatch.StartNew();
        do {T value=get(); if(condition(value)) return value;Thread.Sleep(15);} while(watch.ElapsedMilliseconds<timeout);
        throw new InvalidOperationException("Timed out: "+reason);
    }
    static void Owned(IntPtr window,uint pid) {
        uint actual; GetWindowThreadProcessId(window,out actual);
        if(window==IntPtr.Zero || actual!=pid)throw new InvalidOperationException("Window does not belong to the new probe process.");
    }
    static void Post(IntPtr window,uint pid,uint message,int wp,int lp=0) {
        Owned(window,pid);
        if(!PostMessage(window,message,new IntPtr(wp),new IntPtr(lp)))throw new Win32Exception();
    }
    static int Pack(Point pt){return (pt.X & 0xffff) | ((pt.Y & 0xffff)<<16);}
    static JsonElement State(string file) {
        try {
            using(var data=JsonDocument.Parse(File.ReadAllText(file))) {return data.RootElement.Clone();}
        } catch(IOException) {return default(JsonElement);} catch(JsonException) {return default(JsonElement);}
    }
    static JsonElement Selected(string source,params int[] ids) {
        return Wait(()=>State(source),item=>{
            if(item.ValueKind!=JsonValueKind.Object)return false;
            var selected=new HashSet<int>();
            foreach(var id in item.GetProperty("selected").EnumerateArray())selected.Add(id.GetInt32());
            return selected.SetEquals(ids);
        },"selection readback");
    }
    static object Capture(IntPtr window,uint pid,string output,bool popup=false,IntPtr icon=default(IntPtr)) {
        Owned(window,pid);
        Rect size;
        bool hasRect=popup?GetWindowRect(window,out size):GetClientRect(window,out size);
        if(!hasRect)throw new Win32Exception();
        int width=icon==IntPtr.Zero?size.R-size.L:32;
        int height=icon==IntPtr.Zero?size.B-size.T:32;
        if(width<1||height<1||width>7200||height>4600)throw new InvalidOperationException("Unsafe capture size.");
        IntPtr dc=CreateCompatibleDC(IntPtr.Zero),bits;
        var info=new DIB {Size=40,Width=width,Height=-height,Planes=1,Bits=32};
        IntPtr bitmap=CreateDIBSection(dc,ref info,0,out bits,IntPtr.Zero,0);
        if(dc==IntPtr.Zero||bitmap==IntPtr.Zero||bits==IntPtr.Zero)throw new Win32Exception();
        IntPtr old=SelectObject(dc,bitmap);
        byte[] raw=new byte[width*height*4];
        string how;
        bool ok;
        try {
            if(icon!=IntPtr.Zero){ok=DrawIconEx(dc,0,0,icon,width,height,0,IntPtr.Zero,3);how="window WM_GETICON + DrawIconEx";}
            else {
                ok=PrintWindow(window,dc,popup?2u:3u);how="owned window PrintWindow";
                GdiFlush(); Marshal.Copy(bits,raw,0,raw.Length);
                if(!popup&&(!ok||!Nonuniform(raw))) {
                    // Only use explicit HWND printing. A screen/window DC on an
                    // inactive desktop is not a safe capture source.
                    ok=PrintWindow(window,dc,2u);how="owned window PrintWindow (full contents)";
                }
            }
            GdiFlush(); Marshal.Copy(bits,raw,0,raw.Length);
            bool visiblePixels=Nonuniform(raw);
            if(ok&&visiblePixels) {
                using(var file=new BinaryWriter(File.Open(output,FileMode.CreateNew))){
                    file.Write((ushort)0x4d42);file.Write(54+raw.Length);file.Write(0);file.Write(54);
                    file.Write(40);file.Write(width);file.Write(-height);file.Write((ushort)1);file.Write((ushort)32);
                    file.Write(0);file.Write(raw.Length); file.Write(0);file.Write(0);file.Write(0);file.Write(0);
                    file.Write(raw);
                }
            }
            return new {capture=how, width,height, ok,nonuniform=visiblePixels };
        } finally {SelectObject(dc,old);DeleteObject(bitmap);DeleteDC(dc);}
    }
    static bool Nonuniform(byte[] bytes) {
        for(int i=4;i<bytes.Length;i+=4)
            if(bytes[i]!=bytes[0]||bytes[i+1]!=bytes[1]||bytes[i+2]!=bytes[2])return true;
        return false;
    }
    static Point Center(JsonElement item) {
        var r=item.GetProperty("icon");
        return new Point((r[0].GetInt32()+r[2].GetInt32())/2,(r[1].GetInt32()+r[3].GetInt32())/2);
    }

    static object Context(IntPtr desktop,IntPtr window,uint pid,Point spot,string label,string inspect,string output,params int[] expected) {
        uint ignore; uint tid=GetWindowThreadProcessId(window,out ignore);
        Post(window,pid,0x204,2,Pack(spot)); Post(window,pid,0x205,0,Pack(spot));
        IntPtr popup=Wait(()=>Unique(desktop,pid,"#32768"),w=>w!=IntPtr.Zero&&IsWindowVisible(w),"owned native menu "+label,3500);
        var gui=new Gui{Size=(uint)Marshal.SizeOf<Gui>()};
        bool hasGui=GetGUIThreadInfo(tid,ref gui);
        object bitmap=Capture(popup,pid,Path.Combine(output,label+"-menu.bmp"),true);
        // This is an Escape message addressed to this private menu, not
        // globally injected keyboard input.
        Post(popup,pid,0x0100,0x1b);
        Wait(()=>IsWindowVisible(popup),b=>!b,"native menu dismissed");
        JsonElement result=Wait(()=>State(inspect),s=>{
            if(s.ValueKind!=JsonValueKind.Object)return false;
            var action=s.GetProperty("last_action");
            if(!action.TryGetProperty("state",out var state)||state.GetString()!="dismissed")return false;
            if(action.GetProperty("kind").GetString()!=(expected.Length==0?"desktop-background-menu":"item-menu"))return false;
            var targets=new HashSet<int>();
            var items=action.GetProperty("items");
            if(items.ValueKind==JsonValueKind.Array)
                foreach(var item in items.EnumerateArray())targets.Add(item.GetInt32());
            return targets.SetEquals(expected);
        },"context action "+label);
        return new { menu_exists=true,gui_query=hasGui,flags=gui.Flags,
            menu_owner_is_subject=gui.MenuOwner==window,bitmap,
            selection=result.GetProperty("selected"),action=result.GetProperty("last_action") };
    }
    static object FixtureProperties(IntPtr desktop,IntPtr window,uint pid,Point spot,string inspect,string output) {
        const uint ByPosition=0x400,Disabled=0x3;
        Post(window,pid,0x204,2,Pack(spot));Post(window,pid,0x205,0,Pack(spot));
        IntPtr popup=Wait(()=>Unique(desktop,pid,"#32768"),w=>w!=IntPtr.Zero&&IsWindowVisible(w),"fixture Properties popup");
        var info=new MenuBar{Size=(uint)Marshal.SizeOf<MenuBar>()};
        if(!GetMenuBarInfo(popup,-4,0,ref info)||info.Menu==IntPtr.Zero)
            throw new InvalidOperationException("No public menu handle; will not pick a guessed row.");
        int properties=-1; char mnemonic='\0';
        var counts=new Dictionary<char,int>();
        for(int i=0;i<GetMenuItemCount(info.Menu);i++){
            var label=new StringBuilder(256);
            GetMenuString(info.Menu,(uint)i,label,label.Capacity,ByPosition);
            uint state=GetMenuState(info.Menu,(uint)i,ByPosition);
            if((state&Disabled)!=0)continue;
            string raw=label.ToString(),plain=raw.Replace("&","");
            char key='\0';
            for(int n=0;n+1<raw.Length;n++) {
                if(raw[n]!='&')continue;
                if(raw[n+1]=='&'){n++;continue;}
                key=char.ToLowerInvariant(raw[n+1]);break;
            }
            if(key!='\0')counts[key]=counts.TryGetValue(key,out int total)?total+1:1;
            if(plain.StartsWith("属性",StringComparison.Ordinal)||plain.StartsWith("Properties",StringComparison.OrdinalIgnoreCase)){
                if(GetSubMenu(info.Menu,i)==IntPtr.Zero){properties=i;mnemonic=key;}
            }
        }
        if(properties<0||mnemonic=='\0'||counts[mnemonic]!=1)
            throw new InvalidOperationException("Fixture Properties does not have a unique enabled native menu mnemonic.");
        Post(popup,pid,0x0102,mnemonic); // WM_CHAR, addressed to owned popup only
        IntPtr dialog=Wait(()=>Unique(desktop,pid,"#32770"),w=>w!=IntPtr.Zero&&IsWindowVisible(w),"owned Properties dialog");
        object bitmap=Capture(dialog,pid,Path.Combine(output,"fixture-properties.bmp"),true);
        Post(dialog,pid,0x0111,2); // standard IDCANCEL; no Apply or OK
        Wait(()=>IsWindowVisible(dialog),b=>!b,"closed read-only Properties dialog");
        var document=Wait(()=>State(inspect),s=>s.ValueKind==JsonValueKind.Object
            &&s.GetProperty("last_action").TryGetProperty("verb",out var v)&&v.ValueKind==JsonValueKind.String
            &&v.GetString()=="properties","approved action readback");
        return new { native_properties_item=properties,dialog_bitmap=bitmap,dismissed_via_cancel=true,
            action=document.GetProperty("last_action") };
    }

    public static string Run(string executable,string appClass,string args,string cwd,string inspect,string output) {
        object result=null; Exception error=null;
        var driver=new Thread(()=>{
            IntPtr old=GetThreadDesktop(GetCurrentThreadId());
            IntPtr input=IntPtr.Zero,desk=IntPtr.Zero,window=IntPtr.Zero;
            ProcessInfo p=new ProcessInfo();
            bool started=false; bool closed=false;
            try {
                string name="DesktopDrawing.FixtureEvidence."+Guid.NewGuid().ToString("N");
                input=OpenInputDesktop(0,false,1);
                string actual=DesktopName(input);
                // No desktop switch right and no SwitchDesktop call.
                desk=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x00cf,IntPtr.Zero);
                if(desk==IntPtr.Zero || DesktopName(desk)==actual || !SetThreadDesktop(desk))throw new Win32Exception();
                SetThreadDpiAwarenessContext(new IntPtr(-4));
                var startup=new Startup{Size=(uint)Marshal.SizeOf<Startup>(),Desktop="WinSta0\\"+name};
                var command=new StringBuilder("\""+executable+"\" "+args);
                string errors=Path.Combine(output,"fixture-stderr.txt");
                using(var stdOut=new FileStream(Path.Combine(output,"fixture-stdout.txt"),FileMode.CreateNew,FileAccess.Write,FileShare.ReadWrite))
                using(var stdErr=new FileStream(errors,FileMode.CreateNew,FileAccess.Write,FileShare.ReadWrite)) {
                    startup.Output=stdOut.SafeFileHandle.DangerousGetHandle();
                    startup.Error=stdErr.SafeFileHandle.DangerousGetHandle();
                    startup.Flags=0x100; // STARTF_USESTDHANDLES
                    if(!SetHandleInformation(startup.Output,1,1)||!SetHandleInformation(startup.Error,1,1))throw new Win32Exception();
                    if(!CreateProcess(executable,command,IntPtr.Zero,IntPtr.Zero,true,0x08000000,IntPtr.Zero,cwd,ref startup,out p))throw new Win32Exception();
                }
                started=true;
                window=Wait(()=>Unique(desk,p.Pid,appClass),w=>{
                    if(WaitForSingleObject(p.Process,0)==0){uint code;GetExitCodeProcess(p.Process,out code);throw new InvalidOperationException("Preview exited at startup: "+code+"; "+File.ReadAllText(errors));}
                    return w!=IntPtr.Zero&&IsWindowVisible(w);
                },"visible private preview",18000);
                var initial=Wait(()=>State(inspect),v=>v.ValueKind==JsonValueKind.Object&&v.GetProperty("items").GetArrayLength()>=2,"fixture report");
                var items=initial.GetProperty("items");
                JsonElement itemA=items[0],itemB=items[1];
                int a=itemA.GetProperty("id").GetInt32(),b=itemB.GetProperty("id").GetInt32();
                Point pa=Center(itemA),pb=Center(itemB);
                object render=Capture(window,p.Pid,Path.Combine(output,"fixture-window.bmp"));
                IntPtr icon;
                SendMessageTimeout(window,0x007f,IntPtr.Zero,IntPtr.Zero,2,800,out icon);
                object iconImage=icon==IntPtr.Zero?null:Capture(window,p.Pid,Path.Combine(output,"fixture-app-icon.bmp"),false,icon);
                Post(window,p.Pid,0x0201,1,Pack(pa));
                var down=Selected(inspect,a);
                bool single=initial.GetProperty("single_click").GetBoolean();
                Post(window,p.Pid,single?0x001fu:0x0202u,0,single?0:Pack(pa));
                var singleMenu=Context(desk,window,p.Pid,pa,"single",inspect,output,a);
                var properties=FixtureProperties(desk,window,p.Pid,pa,inspect,output);
                Post(window,p.Pid,0x0201,9,Pack(pb));Post(window,p.Pid,0x0202,8,Pack(pb));
                var added=Selected(inspect,a,b);
                var multiMenu=Context(desk,window,p.Pid,pa,"multi",inspect,output,a,b);
                Rect bounds;
                GetClientRect(window,out bounds);
                var blankMenu=Context(desk,window,p.Pid,new Point(bounds.R-60,bounds.B-60),"empty",inspect,output);
                Post(window,p.Pid,0x0112,0xf060);
                if(WaitForSingleObject(p.Process,8000)!=0)throw new InvalidOperationException("The normal system close did not stop the preview.");
                closed=true; uint exit;GetExitCodeProcess(p.Process,out exit);
                result=new {process_id=p.Pid,isolated_input_desktop=DesktopName(input)==actual,
                    cwd,device_dpi=initial.GetProperty("dpi"),plant_count=items.GetArrayLength(),
                    icon_image=iconImage,render,first_item_name=itemA.GetProperty("name"),
                    first_down=down.GetProperty("selected"),ctrl_added=added.GetProperty("selected"),
                    single_menu=singleMenu,properties,multi_menu=multiMenu,empty_menu=blankMenu,
                    close_exit=exit,normal_exit=closed&&exit==0 };
            } catch(Exception e){error=e;}
            finally {
                if(started && !closed && WaitForSingleObject(p.Process,0)!=0 && window!=IntPtr.Zero){
                    uint owner; GetWindowThreadProcessId(window,out owner);
                    if(owner==p.Pid){PostMessage(window,0x001f,IntPtr.Zero,IntPtr.Zero);PostMessage(window,0x0010,IntPtr.Zero,IntPtr.Zero);WaitForSingleObject(p.Process,3500);}
                }
                if(started && WaitForSingleObject(p.Process,0)!=0){
                    // Stop only the private fixture child this harness created.
                    try {using(var subject=Process.GetProcessById((int)p.Pid)){subject.Kill();subject.WaitForExit(2500);}}
                    catch(ArgumentException) {} // already exited
                }
                if(p.Thread!=IntPtr.Zero)CloseHandle(p.Thread);
                if(p.Process!=IntPtr.Zero)CloseHandle(p.Process);
                if(old!=IntPtr.Zero)SetThreadDesktop(old);
                if(desk!=IntPtr.Zero)CloseDesktop(desk);
                if(input!=IntPtr.Zero)CloseDesktop(input);
            }
        });
        driver.Start();driver.Join();
        if(error!=null)throw error;
        return JsonSerializer.Serialize(result,new JsonSerializerOptions{WriteIndented=true});
    }
}
}
