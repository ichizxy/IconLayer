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
public static partial class FixtureProbe {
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
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd,StringBuilder text,int size);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr hwnd,int id);
    [DllImport("user32.dll")] static extern uint GetClipboardSequenceNumber();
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
    [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW",CharSet=CharSet.Unicode)] static extern IntPtr SendTextTimeout(IntPtr hwnd,uint message,IntPtr wp,string text,uint flags,uint timeout,out IntPtr result);
    [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW",CharSet=CharSet.Unicode)] static extern IntPtr ReadTextTimeout(IntPtr hwnd,uint message,IntPtr wp,StringBuilder text,uint flags,uint timeout,out IntPtr result);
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
    sealed class MenuRow {
        public int position {get;set;}
        public string label {get;set;}
        public bool enabled {get;set;}
        public bool submenu {get;set;}
        public char mnemonic {get;set;}
    }
    static List<MenuRow> ReadRows(IntPtr popup,uint pid) {
        Owned(popup,pid);
        var info=new MenuBar{Size=(uint)Marshal.SizeOf<MenuBar>()};
        if(!GetMenuBarInfo(popup,-4,0,ref info)||info.Menu==IntPtr.Zero)
            throw new InvalidOperationException("No public HMENU for the verified owned popup.");
        var rows=new List<MenuRow>();
        const uint ByPosition=0x400,Disabled=3;
        for(int i=0;i<GetMenuItemCount(info.Menu);i++){
            var label=new StringBuilder(256);
            GetMenuString(info.Menu,(uint)i,label,label.Capacity,ByPosition);
            if(label.Length==0)continue;
            uint state=GetMenuState(info.Menu,(uint)i,ByPosition);
            if(state==uint.MaxValue)throw new InvalidOperationException("Reading a verified popup row failed.");
            string raw=label.ToString();
            char key='\0';
            for(int n=0;n+1<raw.Length;n++) {
                if(raw[n]!='&')continue;
                if(raw[n+1]=='&'){n++;continue;}
                key=char.ToLowerInvariant(raw[n+1]);break;
            }
            rows.Add(new MenuRow {position=i,label=raw,enabled=(state&Disabled)==0,
                submenu=GetSubMenu(info.Menu,i)!=IntPtr.Zero,mnemonic=key});
        }
        return rows;
    }
    static MenuRow InvokeFixtureLeaf(IntPtr popup,uint pid,string chinese,string english) {
        var rows=ReadRows(popup,pid);
        MenuRow chosen=null;
        foreach(var row in rows) {
            if(!row.enabled||row.submenu)continue;
            string plain=row.label.Replace("&","");
            if(!plain.StartsWith(chinese,StringComparison.Ordinal)&&!plain.StartsWith(english,StringComparison.OrdinalIgnoreCase))continue;
            if(chosen!=null)throw new InvalidOperationException("Ambiguous enabled fixture command: "+english);
            chosen=row;
        }
        if(chosen==null||chosen.mnemonic=='\0'||rows.FindAll(r=>r.enabled&&r.mnemonic==chosen.mnemonic).Count!=1)
            throw new InvalidOperationException("No unique enabled native fixture mnemonic: "+english);
        Post(popup,pid,0x0102,chosen.mnemonic); // WM_CHAR sent only to owned popup
        return chosen;
    }
    static bool Verb(JsonElement value,string verb) {
        return value.ValueKind==JsonValueKind.Object
            &&value.GetProperty("last_action").TryGetProperty("verb",out var v)
            &&v.ValueKind==JsonValueKind.String&&v.GetString()==verb;
    }

    static object Context(IntPtr desktop,IntPtr window,uint pid,Point spot,string label,string inspect,string output,params int[] expected) {
        uint ignore; uint tid=GetWindowThreadProcessId(window,out ignore);
        Post(window,pid,0x204,2,Pack(spot)); Post(window,pid,0x205,0,Pack(spot));
        IntPtr popup=Wait(()=>Unique(desktop,pid,"#32768"),w=>w!=IntPtr.Zero&&IsWindowVisible(w),"owned native menu "+label,3500);
        var gui=new Gui{Size=(uint)Marshal.SizeOf<Gui>()};
        bool hasGui=GetGUIThreadInfo(tid,ref gui);
        var rows=ReadRows(popup,pid);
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
            menu_owner_is_subject=gui.MenuOwner==window,rows,bitmap,
            selection=result.GetProperty("selected"),action=result.GetProperty("last_action") };
    }
    static object FixtureProperties(IntPtr desktop,IntPtr window,uint pid,Point spot,string inspect,string output) {
        Post(window,pid,0x204,2,Pack(spot));Post(window,pid,0x205,0,Pack(spot));
        IntPtr popup=Wait(()=>Unique(desktop,pid,"#32768"),w=>w!=IntPtr.Zero&&IsWindowVisible(w),"fixture Properties popup");
        var properties=InvokeFixtureLeaf(popup,pid,"属性","Properties");
        IntPtr dialog=Wait(()=>Unique(desktop,pid,"#32770"),w=>w!=IntPtr.Zero&&IsWindowVisible(w),"owned Properties dialog");
        string caption=TitleOf(dialog);
        if(!caption.Contains("01 计划.txt",StringComparison.Ordinal))
            throw new InvalidOperationException("Properties did not open for the verified fixture file.");
        object bitmap=Capture(dialog,pid,Path.Combine(output,"fixture-properties.bmp"),true);
        Post(dialog,pid,0x0111,2); // standard IDCANCEL; no Apply or OK
        Wait(()=>IsWindowVisible(dialog),b=>!b,"closed read-only Properties dialog");
        var document=Wait(()=>State(inspect),s=>Verb(s,"properties"),"approved action readback");
        return new { native_properties_item=properties,dialog_caption=caption,dialog_bitmap=bitmap,dismissed_via_cancel=true,
            action=document.GetProperty("last_action") };
    }

    static string TitleOf(IntPtr window) {
        var title=new StringBuilder(256);GetWindowText(window,title,title.Capacity);return title.ToString();
    }
    static string FindFixture(string temp,uint pid) {
        string[] roots=Directory.GetDirectories(temp,"desktop-drawing-"+pid+"-*",SearchOption.TopDirectoryOnly);
        if(roots.Length!=1||(File.GetAttributes(roots[0])&FileAttributes.ReparsePoint)!=0)
            throw new InvalidOperationException("Cannot uniquely locate the private fixture.");
        string marker=Path.Combine(roots[0],".self-draw-desktop-fixture");
        if((File.GetAttributes(marker)&FileAttributes.ReparsePoint)!=0||File.ReadAllText(marker)!="self-draw-desktop-fixture-v1")
            throw new InvalidOperationException("Unexpected fixture marker.");
        return roots[0];
    }
    static object FixtureRename(IntPtr desktop,IntPtr window,uint pid,Point spot,string inspect,string output,string temp) {
        const string previous="01 计划.txt", next="01 计划-验收.txt";
        string sample=FindFixture(temp,pid);
        string before=Path.Combine(sample,previous),after=Path.Combine(sample,next),neighbor=Path.Combine(sample,"03 备忘.txt");
        if((File.GetAttributes(before)&FileAttributes.ReparsePoint)!=0||(File.GetAttributes(neighbor)&FileAttributes.ReparsePoint)!=0
            ||File.Exists(after)||Directory.Exists(after))throw new InvalidOperationException("Unexpected private fixture contents.");
        string own=File.ReadAllText(before),other=File.ReadAllText(neighbor);
        JsonElement initial=State(inspect);
        var originalItem=initial.GetProperty("items")[0];
        object bitmap=null;
        foreach(bool submit in new[]{false,true}) {
            Post(window,pid,0x204,2,Pack(spot));Post(window,pid,0x205,0,Pack(spot));
            IntPtr popup=Wait(()=>Unique(desktop,pid,"#32768"),w=>w!=IntPtr.Zero&&IsWindowVisible(w),"fixture Rename popup");
            InvokeFixtureLeaf(popup,pid,"重命名","Rename");
            IntPtr dialog=Wait(()=>Unique(desktop,pid,"#32770"),w=>w!=IntPtr.Zero&&IsWindowVisible(w)
                &&(TitleOf(w)=="重命名"||TitleOf(w)=="Rename"),"owned rename prompt");
            IntPtr editor=GetDlgItem(dialog,100);
            Owned(editor,pid);
            if(!ClassOf(editor).Equals("Edit",StringComparison.OrdinalIgnoreCase))throw new InvalidOperationException("Not the fixture name editor.");
            // Ask Windows what it actually exposes as the editable name; it
            // can omit the extension depending on the user's Explorer setting.
            var editedName=new StringBuilder(256);
            IntPtr result;
            if(ReadTextTimeout(editor,0x000d,new IntPtr(editedName.Capacity),editedName,2,1000,out result)==IntPtr.Zero)
                throw new InvalidOperationException("Cannot read the private fixture editor.");
            string displayed=editedName.ToString();
            if(displayed!=previous&&displayed!=Path.GetFileNameWithoutExtension(previous))
                throw new InvalidOperationException("Rename prompt did not target the verified first fixture item.");
            string newName=displayed==previous?next:Path.GetFileNameWithoutExtension(next);
            if(SendTextTimeout(editor,0x000c,IntPtr.Zero,newName,2,1000,out result)==IntPtr.Zero||result==IntPtr.Zero)
                throw new InvalidOperationException("Cannot type the known disposable name.");
            if(!submit)bitmap=Capture(dialog,pid,Path.Combine(output,"fixture-rename.bmp"),true);
            Post(dialog,pid,0x0111,submit?1:2);
            Wait(()=>IsWindowVisible(dialog),b=>!b,"fixture rename prompt closed");
            if(!submit) {
                Wait(()=>State(inspect),s=>s.ValueKind==JsonValueKind.Object
                    &&s.GetProperty("last_action").GetProperty("state").GetString()=="dismissed","rename canceled");
                if(File.ReadAllText(before)!=own||File.Exists(after))throw new InvalidOperationException("Cancel changed the disposable file.");
            }
        }
        var renamed=Wait(()=>State(inspect),s=>Verb(s,"rename")&&s.GetProperty("last_action").GetProperty("state").GetString()=="renamed","completed rename fixture action");
        if(File.Exists(before)||File.ReadAllText(after)!=own||File.ReadAllText(neighbor)!=other)
            throw new InvalidOperationException("The Shell rename did not preserve the exact intended fixture and its neighbor.");
        var painted=Wait(()=>State(inspect),s=>{
            if(!Verb(s,"rename"))return false;
            foreach(var item in s.GetProperty("items").EnumerateArray())
                if(item.GetProperty("filename").GetString()==next)return true;
            return false;
        },"renamed item refreshed in the original preview");
        JsonElement updatedItem=default(JsonElement);
        foreach(var entry in painted.GetProperty("items").EnumerateArray())
            if(entry.GetProperty("filename").GetString()==next)updatedItem=entry;
        return new { before=previous,after=next,cancel_preserved_original=true,content_preserved=true,other_fixture_preserved=true,
            dialog_bitmap=bitmap,action=renamed.GetProperty("last_action"),
            original_id=originalItem.GetProperty("id"),updated_id=updatedItem.GetProperty("id"),
            original_cell=originalItem.GetProperty("cell"),updated_cell=updatedItem.GetProperty("cell"),
            original_selection=initial.GetProperty("selected"),updated_selection=painted.GetProperty("selected"),
            original_focus=initial.GetProperty("focus"),updated_focus=painted.GetProperty("focus"),
            title_updated_in_same_window=true };
    }

    public static string Run(string executable,string appClass,string args,string cwd,string inspect,string output,string temp=null) {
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
                uint clipboardBefore=GetClipboardSequenceNumber();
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
                var folderMenu=Context(desk,window,p.Pid,pb,"folder",inspect,output,b);
                Post(window,p.Pid,0x0201,1,Pack(pa));
                Selected(inspect,a);
                Post(window,p.Pid,single?0x001fu:0x0202u,0,single?0:Pack(pa));
                Post(window,p.Pid,0x0201,9,Pack(pb));Post(window,p.Pid,0x0202,8,Pack(pb));
                var added=Selected(inspect,a,b);
                var multiMenu=Context(desk,window,p.Pid,pa,"multi",inspect,output,a,b);
                Rect bounds;
                GetClientRect(window,out bounds);
                var blankMenu=Context(desk,window,p.Pid,new Point(bounds.R-60,bounds.B-60),"empty",inspect,output);
                object rename=null;
                if(!String.IsNullOrEmpty(temp)){
                    Post(window,p.Pid,0x0201,1,Pack(pa));
                    Selected(inspect,a);
                    Post(window,p.Pid,single?0x001fu:0x0202u,0,single?0:Pack(pa));
                    rename=FixtureRename(desk,window,p.Pid,pa,inspect,output,temp);
                }
                uint clipboardAfter=GetClipboardSequenceNumber();
                Post(window,p.Pid,0x0112,0xf060);
                if(WaitForSingleObject(p.Process,8000)!=0)throw new InvalidOperationException("The normal system close did not stop the preview.");
                closed=true; uint exit;GetExitCodeProcess(p.Process,out exit);
                result=new {process_id=p.Pid,isolated_input_desktop=DesktopName(input)==actual,
                    cwd,device_dpi=initial.GetProperty("dpi"),plant_count=items.GetArrayLength(),
                    icon_image=iconImage,render,first_item_name=itemA.GetProperty("name"),
                    first_down=down.GetProperty("selected"),ctrl_added=added.GetProperty("selected"),
                    single_menu=singleMenu,properties,folder_menu=folderMenu,multi_menu=multiMenu,empty_menu=blankMenu,rename,
                    clipboard_sequence_before=clipboardBefore,clipboard_sequence_after=clipboardAfter,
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
