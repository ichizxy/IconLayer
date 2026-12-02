// The same private Win32 desktop and HWND-only facilities as FixtureProbe.
// No global keyboard or pointer input and no screen capture.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Threading;

namespace DesktopDrawingEvidence {
public static partial class FixtureProbe {
    const string DrawingPreview="DesktopOrganizer.DesktopDrawing.Preview.v1";
    const uint Move=0x0200, LeftDown=0x0201, LeftUp=0x0202, KeyDown=0x0100, Cancel=0x001f, Close=0x0010;
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from,uint to,bool attach);
    [DllImport("user32.dll")] static extern bool SetKeyboardState(byte[] state);
    [DllImport("user32.dll")] static extern bool GetKeyboardState(byte[] state);
    [DllImport("user32.dll",EntryPoint="PeekMessageW")] static extern bool PeekMessage(IntPtr buffer,IntPtr owner,uint min,uint max,uint flags);
    [DllImport("user32.dll")] static extern bool UpdateWindow(IntPtr window);
    [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr process,uint code);

    static void Check(bool success,string reason) { if(!success)throw new InvalidOperationException(reason); }
    static JsonElement Data(JsonElement s)=>s.GetProperty("organizer");
    static long Revision(JsonElement s)=>Data(s).GetProperty("revision").GetInt64();
    static string Home(JsonElement item)=>item.GetProperty("home").GetProperty("kind").GetString();
    static int RenderId(JsonElement item)=>item.GetProperty("id").GetInt32();
    static bool Same(JsonElement a,JsonElement b) {
        if(a.ValueKind!=b.ValueKind)return false;
        switch(a.ValueKind) {
            case JsonValueKind.Object:
                return a.EnumerateObject().Count()==b.EnumerateObject().Count()
                    &&a.EnumerateObject().All(p=>b.TryGetProperty(p.Name,out var v)&&Same(p.Value,v));
            case JsonValueKind.Array:
                return a.GetArrayLength()==b.GetArrayLength()&&a.EnumerateArray().Zip(b.EnumerateArray(),Same).All(v=>v);
            case JsonValueKind.String: return a.GetString()==b.GetString();
            default: return a.GetRawText()==b.GetRawText();
        }
    }
    static JsonElement ModelItem(JsonElement s,string path)=>Data(s).GetProperty("items").EnumerateArray().Single(
        row=>String.Equals(path,row.GetProperty("source").GetString(),StringComparison.OrdinalIgnoreCase));
    static JsonElement DrawnItem(JsonElement s,string path)=>s.GetProperty("items").EnumerateArray().Single(
        row=>Path.GetFileName(path)==row.GetProperty("filename").GetString());
    static JsonElement Box(JsonElement s)=>Data(s).GetProperty("boxes").EnumerateArray().Single();
    static JsonElement BoxUI(JsonElement s)=>s.GetProperty("organizer_ui").GetProperty("boxes").EnumerateArray().Single();
    static Rect Bounds(JsonElement v)=>new Rect{L=v[0].GetInt32(),T=v[1].GetInt32(),R=v[2].GetInt32(),B=v[3].GetInt32()};
    static Point Middle(Rect r)=>new Point((r.L+r.R)/2,(r.T+r.B)/2);
    static bool Contains(Rect r,Point p)=>p.X>=r.L&&p.X<r.R&&p.Y>=r.T&&p.Y<r.B;
    static bool Only(JsonElement s,int id)=>s.GetProperty("selected").EnumerateArray().Select(v=>v.GetInt32()).SequenceEqual(new[]{id});
    static JsonElement OSState(string path) {
        try {
            using(var stream=new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete))
            using(var doc=JsonDocument.Parse(stream))return doc.RootElement.Clone();
        } catch(IOException) {return default(JsonElement);} catch(JsonException) {return default(JsonElement);}
    }
    static JsonElement Observe(string path,Func<JsonElement,bool> ready,string reason)=>Wait(()=>OSState(path),
        s=>s.ValueKind==JsonValueKind.Object&&s.TryGetProperty("organizer",out var organizer)
            &&organizer.ValueKind==JsonValueKind.Object&&ready(s),reason);
    static string QuoteArgument(string value) {
        // Quote even simple arguments; double terminal backslashes and those before quotes.
        var result=new StringBuilder().Append('"'); int slashes=0;
        foreach(char ch in value) {
            if(ch=='\\'){++slashes;continue;}
            result.Append('\\',ch=='"'?2*slashes+1:slashes).Append(ch); slashes=0;
        }
        return result.Append('\\',2*slashes).Append('"').ToString();
    }

    sealed class Candidate:IDisposable {
        readonly IntPtr desktop;
        ProcessInfo process;
        public uint Pid=>process.Pid;
        public IntPtr Window {get;private set;}
        public Candidate(IntPtr desktop,string name,string exe,string cwd,string output,string label,params string[] args) {
            this.desktop=desktop;
            var startup=new Startup{Size=(uint)Marshal.SizeOf<Startup>(),Desktop="WinSta0\\"+name,Flags=0x100};
            var command=new StringBuilder(String.Join(" ",new[]{exe}.Concat(args).Select(QuoteArgument)));
            using(var stdout=File.Open(Path.Combine(output,label+"-stdout.txt"),FileMode.CreateNew,FileAccess.Write,FileShare.ReadWrite))
            using(var stderr=File.Open(Path.Combine(output,label+"-stderr.txt"),FileMode.CreateNew,FileAccess.Write,FileShare.ReadWrite)) {
                startup.Output=stdout.SafeFileHandle.DangerousGetHandle();
                startup.Error=stderr.SafeFileHandle.DangerousGetHandle();
                if(!SetHandleInformation(startup.Output,1,1)||!SetHandleInformation(startup.Error,1,1)
                    ||!CreateProcess(exe,command,IntPtr.Zero,IntPtr.Zero,true,0x08000000,IntPtr.Zero,cwd,ref startup,out process))
                    throw new Win32Exception();
            }
        }
        public void FindWindow() {
            Window=Wait(()=>Unique(desktop,Pid,DrawingPreview),w=>{
                if(WaitForSingleObject(process.Process,0)==0) {
                    GetExitCodeProcess(process.Process,out uint exit);
                    throw new InvalidOperationException("Candidate exited before displaying its isolated preview: "+exit);
                }
                return w!=IntPtr.Zero&&IsWindowVisible(w);
            },"private candidate window",18000);
            Owned(Window,Pid);
        }
        public void Post(uint message,int w=0,int l=0)=>FixtureProbe.Post(Window,Pid,message,w,l);
        public void Mouse(uint message,Point p,int flags=0) {
            Check(GetClientRect(Window,out var client)&&Contains(client,p),$"Point outside candidate client: {p.X},{p.Y}");
            Post(message,flags,Pack(p));
        }
        public void Click(Point point) {Mouse(LeftDown,point,1);Mouse(LeftUp,point);}
        public void Drag(Point from,Point to) {
            Mouse(LeftDown,from,1);
            for(int s=1;s<=4;++s)Mouse(Move,new Point(from.X+(to.X-from.X)*s/4,from.Y+(to.Y-from.Y)*s/4),1);
            Mouse(LeftUp,to);
        }
        public T Shortcut<T>(int vk,Func<T> awaitEffect,bool shift=false) {
            // The driver's message queue is attached only to our verified private HWND queue.
            // A local keyboard-state update makes GetKeyState behave like an actual modifier
            // without pressing a device key or changing the input desktop's keyboard queue.
            Owned(Window,Pid);
            uint thread=GetWindowThreadProcessId(Window,out _), driver=GetCurrentThreadId();
            Check(Window==Unique(desktop,Pid,DrawingPreview)&&DesktopName(desktop)==DesktopName(GetThreadDesktop(driver)),"Shortcut target is not private.");
            var ignored=Marshal.AllocHGlobal(64);
            try {PeekMessage(ignored,IntPtr.Zero,0,0,0);} finally {Marshal.FreeHGlobal(ignored);}
            Check(AttachThreadInput(driver,thread,true),"Cannot attach to the private window keyboard queue.");
            var saved=new byte[256];
            try {
                Check(GetKeyboardState(saved),"Cannot read private keyboard state.");
                var pressed=(byte[])saved.Clone(); pressed[0x11]=0x80;
                if(shift)pressed[0x10]=0x80;
                Check(SetKeyboardState(pressed),"Cannot set private modifier state.");
                Post(KeyDown,vk,1);
                return awaitEffect();
            } finally {
                SetKeyboardState(saved);
                AttachThreadInput(driver,thread,false);
            }
        }
        public object Image(string output,string label) {
            Owned(Window,Pid);
            UpdateWindow(Window);
            var captured=Capture(Window,Pid,Path.Combine(output,label+".bmp"));
            Write(Path.Combine(output,label+"-capture.json"),captured);
            return captured;
        }
        public void ExpectExit() {
            Check(WaitForSingleObject(process.Process,8000)==0,"Candidate did not exit normally.");
            Check(GetExitCodeProcess(process.Process,out uint exit)&&exit==0,"Candidate returned a failure exit status.");
        }
        public void Dispose() {
            if(process.Process==IntPtr.Zero)return;
            if(WaitForSingleObject(process.Process,0)!=0) {
                var window=Window!=IntPtr.Zero?Window:Unique(desktop,Pid,DrawingPreview);
                if(window!=IntPtr.Zero) {
                    GetWindowThreadProcessId(window,out uint owner);
                    if(owner==Pid) {
                        PostMessage(window,Cancel,IntPtr.Zero,IntPtr.Zero);
                        PostMessage(window,Close,IntPtr.Zero,IntPtr.Zero);
                        WaitForSingleObject(process.Process,2200);
                    }
                }
                // This is the original CreateProcess handle, never a looked-up resident PID.
                if(WaitForSingleObject(process.Process,0)!=0) {
                    TerminateProcess(process.Process,1); WaitForSingleObject(process.Process,2200);
                }
            }
            CloseHandle(process.Thread); CloseHandle(process.Process); process.Process=IntPtr.Zero;
        }
    }

    static JsonSerializerOptions EvidenceJson=>new JsonSerializerOptions{WriteIndented=true};
    static void Write(string path,object value)=>File.WriteAllText(path,JsonSerializer.Serialize(value,EvidenceJson));
    static object FileState(string path) {
        var f=new FileInfo(path);
        return new {path,bytes=f.Length,attributes=f.Attributes.ToString(),created_utc=f.CreationTimeUtc,modified_utc=f.LastWriteTimeUtc};
    }

    static void CompareBoxShift(JsonElement before,JsonElement after,string path) {
        var oldBox=Bounds(BoxUI(before).GetProperty("rect")); var newBox=Bounds(BoxUI(after).GetProperty("rect"));
        var oldItem=Center(DrawnItem(before,path)); var newItem=Center(DrawnItem(after,path));
        int dx=newBox.L-oldBox.L,dy=newBox.T-oldBox.T;
        Check(Math.Abs(dx)+Math.Abs(dy)>=30,"The box did not visibly move.");
        Check(Math.Abs(dx-newItem.X+oldItem.X)<=2&&Math.Abs(dy-newItem.Y+oldItem.Y)<=2,"A did not travel with the box.");
        Check(!Contains(Bounds(DrawnItem(after,path).GetProperty("hit_icon")),oldItem),"A's old icon still overlaps its new hit target.");
    }

    static void LayoutState(JsonElement state,string a,string b,string aHome) {
        var ma=ModelItem(state,a); var mb=ModelItem(state,b);
        Check(Data(state).GetProperty("items").GetArrayLength()==2&&state.GetProperty("items").GetArrayLength()==2,"Expected exactly two source and two visible items.");
        Check(Home(ma)==aHome&&Home(mb)=="desktop","Unexpected A/B home in Snapshot.");
        var members=Box(state).GetProperty("members");
        Check(members.GetArrayLength()==(aHome=="box"?1:0),"Box membership disagrees with the item projection.");
        if(aHome=="box") {
            Check(Same(members[0],ma.GetProperty("id")),"The boxed member is not A.");
            var body=Bounds(BoxUI(state).GetProperty("body"));
            Check(Contains(body,Center(DrawnItem(state,a))),"The boxed icon isn't drawn inside the box.");
        }
        // A foreground box may cover B without changing B's logical home or cell.
        // These are checked independently of the overlay in the round trip.
        foreach(string path in new[]{a,b}) {
            var row=DrawnItem(state,path);
            var icon=Bounds(row.GetProperty("icon")); var hit=Bounds(row.GetProperty("hit_icon"));
            Check(Contains(hit,new Point(icon.L,icon.T))&&Contains(hit,new Point(icon.R-1,icon.B-1)),"The hit area does not cover the drawn icon: "+path);
            Check(Same(row.GetProperty("organizer_id"),ModelItem(state,path).GetProperty("id")),"Drawn row is not sourced from the organizer item: "+path);
        }
    }

    static JsonElement CreateFixtureBox(Candidate candidate,string report,JsonElement before,string reason) {
        Func<JsonElement> created=()=>Observe(report,s=>Data(s).GetProperty("boxes").GetArrayLength()==1,reason);
        var control=before.GetProperty("organizer_ui").GetProperty("create");
        if(control.ValueKind==JsonValueKind.Array) { // historical Releases
            candidate.Click(Middle(Bounds(control)));
            return created();
        }
        return candidate.Shortcut(0x4e,created,shift:true);
    }

    static JsonElement MenuMove(IntPtr desktop,Candidate candidate,string report,JsonElement before,string path,string expected) {
        int id=RenderId(DrawnItem(before,path));
        candidate.Mouse(LeftDown,Center(DrawnItem(before,path)),1);
        Observe(report,s=>Only(s,id),"keyboard selection is exclusively A");
        candidate.Post(Cancel);
        IntPtr popup=candidate.Shortcut(0x4d,()=>Wait(()=>Unique(desktop,candidate.Pid,"#32768"),
            w=>w!=IntPtr.Zero&&IsWindowVisible(w),"private organizer menu"));
        var rows=ReadRows(popup,candidate.Pid);
        var first=rows.First(r=>r.enabled&&!r.submenu);
        string label=first.label.Replace("&",String.Empty);
        if(expected=="desktop")Check(label.Contains("移出",StringComparison.Ordinal)||label.Contains("Remove",StringComparison.OrdinalIgnoreCase),"The first menu entry does not remove A from the box: "+label);
        else Check(label.Contains(Box(before).GetProperty("title").GetString(),StringComparison.Ordinal),"The first menu entry does not name the target box: "+label);
        Post(popup,candidate.Pid,KeyDown,0x28);
        Post(popup,candidate.Pid,KeyDown,0x0d);
        return Observe(report,s=>Revision(s)>Revision(before)&&Home(ModelItem(s,path))==expected,"keyboard command "+expected);
    }

    static void CheckAgentSnapshot(IntPtr desktop,string name,string executable,string output,Candidate preview,string stage,JsonElement inspect) {
        var label="agent-"+stage;
        using(var cli=new Candidate(desktop,name,executable,output,output,label,
            "--organizer","{\"version\":1,\"op\":\"snapshot\"}","--preview-pid",preview.Pid.ToString()))cli.ExpectExit();
        var response=OSState(Path.Combine(output,label+"-stdout.txt"));
        Check(response.ValueKind==JsonValueKind.Object&&response.GetProperty("ok").GetBoolean(),"Agent could not read the isolated running preview.");
        Check(response.GetProperty("commit").ValueKind==JsonValueKind.Null,"Agent snapshot unexpectedly committed a change.");
        Check(Same(response.GetProperty("snapshot"),Data(inspect)),"Agent and HWND emitted different organizer Snapshots.");
        Check(Same(response.GetProperty("ui"),inspect.GetProperty("organizer_ui")),"Agent and HWND emitted different rendered geometry.");
    }

    public static string RunOrganizerM1(string executable,string fixture,string a,string b,string output) {
        object result=null; Exception failure=null;
        var driver=new Thread(()=>{
            IntPtr previous=GetThreadDesktop(GetCurrentThreadId());
            IntPtr input=IntPtr.Zero,desk=IntPtr.Zero;
            string name="DesktopDrawing.OrganizerM1."+Guid.NewGuid().ToString("N");
            try {
                input=OpenInputDesktop(0,false,1);
                string active=DesktopName(input);
                // 0x00cf deliberately omits DESKTOP_SWITCHDESKTOP.
                desk=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x00cf,IntPtr.Zero);
                Check(desk!=IntPtr.Zero&&DesktopName(desk)==name&&name!=active&&SetThreadDesktop(desk),"Could not verify an inactive private desktop.");
                SetThreadDpiAwarenessContext(new IntPtr(-4));
                string report=Path.Combine(output,"inspect.json"), layout=Path.Combine(output,"layout.json");
                string[] args={"--preview","--fixture",fixture,"--inspect",report,"--layout-state",layout};
                var aBytes=File.ReadAllBytes(a); var bBytes=File.ReadAllBytes(b);
                var diskBefore=new[]{FileState(a),FileState(b)};
                Write(Path.Combine(output,"00-source-files.json"),diskBefore);
                var images=new Dictionary<string,object>();
                JsonElement start,boxed,moved;
                uint firstPid;
                using(var candidate=new Candidate(desk,name,executable,output,output,"first",args)) {
                    candidate.FindWindow(); firstPid=candidate.Pid;
                    start=Observe(report,s=>s.GetProperty("items").GetArrayLength()==2,"A/B startup snapshot");
                    Check(Home(ModelItem(start,a))=="desktop"&&Home(ModelItem(start,b))=="desktop","New fixture A/B must be loose.");
                    Check(Data(start).GetProperty("boxes").GetArrayLength()==0,"New run must start with no box.");
                    Write(Path.Combine(output,"01-initial.json"),start);
                    var created=CreateFixtureBox(candidate,report,start,"created box");
                    LayoutState(created,a,b,"desktop");
                    var body=Bounds(BoxUI(created).GetProperty("body"));
                    var originalA=Center(DrawnItem(created,a));
                    candidate.Drag(originalA,Middle(body));
                    boxed=Observe(report,s=>Home(ModelItem(s,a))=="box","A mouse drop into box");
                    Check(Revision(boxed)==Revision(created)+1,"A's mouse drop was not one commit.");
                    LayoutState(boxed,a,b,"box");
                    Check(Same(DrawnItem(boxed,b).GetProperty("icon"),DrawnItem(created,b).GetProperty("icon")),"B moved when A entered the box.");
                    Write(Path.Combine(output,"02-boxed.json"),boxed);
                    images["boxed"]=candidate.Image(output,"02-boxed");
                    var header=Bounds(BoxUI(boxed).GetProperty("header"));
                    var frame=Bounds(BoxUI(boxed).GetProperty("rect"));
                    var grab=new Point(header.L+(header.R-header.L)/3,(header.T+header.B)/2);
                    GetClientRect(candidate.Window,out var client);
                    int xHint=client.R-frame.R>140?105:-105, yHint=client.B-frame.B>145?120:-120;
                    if(frame.L+xHint<client.L)xHint=0;
                    if(frame.T+yHint<client.T)yHint=0;
                    var end=new Point(grab.X+xHint,grab.Y+yHint);
                    candidate.Drag(grab,end);
                    moved=Observe(report,s=>!Same(Box(s).GetProperty("bounds"),Box(boxed).GetProperty("bounds")),"moved box");
                    Check(Revision(moved)==Revision(boxed)+1,"Box movement was not one commit.");
                    LayoutState(moved,a,b,"box"); CompareBoxShift(boxed,moved,a);
                    Check(Same(DrawnItem(moved,b).GetProperty("icon"),DrawnItem(boxed,b).GetProperty("icon")),"B moved along with the box.");
                    Write(Path.Combine(output,"03-moved.json"),moved);
                    images["moved"]=candidate.Image(output,"03-moved");
                    Check(File.Exists(layout),"The box movement has no persisted layout state.");
                    candidate.Post(Close); candidate.ExpectExit();
                }
                var saved=OSState(layout);
                Check(saved.GetProperty("version").GetInt32()==1,"Unexpected disk schema version.");
                var savedLayout=saved.GetProperty("layout");
                var savedBox=savedLayout.GetProperty("boxes").EnumerateObject().Single().Value;
                Check(savedLayout.GetProperty("revision").GetInt64()==Revision(moved)&&Same(savedBox,Box(moved)),"The saved box does not match the last rendered Snapshot.");
                File.Copy(layout,Path.Combine(output,"04-layout-before-restart.json"));
                // Use a fresh report for launch two so stale JSON cannot satisfy a boot check.
                report=Path.Combine(output,"inspect-restart.json"); args[4]=report;
                JsonElement restarted,keyboardOut,keyboardIn,returned;
                uint secondPid;
                using(var candidate=new Candidate(desk,name,executable,output,output,"restart",args)) {
                    candidate.FindWindow(); secondPid=candidate.Pid;
                    Check(secondPid!=firstPid,"The preview was not relaunched as a new process.");
                    restarted=Observe(report,s=>s.GetProperty("items").GetArrayLength()==2,"A/B restart snapshot");
                    Check(Same(Data(restarted),Data(moved)),"On restart the persisted Snapshot, including revision, changed.");
                    Check(Same(BoxUI(restarted),BoxUI(moved)),"The restarted box's client geometry changed.");
                    LayoutState(restarted,a,b,"box");
                    foreach(string path in new[]{a,b})
                        Check(Same(DrawnItem(restarted,path).GetProperty("icon"),DrawnItem(moved,path).GetProperty("icon")),"Restart changed icon coordinates for "+path);
                    Write(Path.Combine(output,"05-restarted.json"),restarted);
                    images["restarted"]=candidate.Image(output,"05-restarted");
                    CheckAgentSnapshot(desk,name,executable,output,candidate,"restarted",restarted);

                    // Press and cancel rather than release into an external application.
                    candidate.Mouse(LeftDown,Center(DrawnItem(restarted,a)),1);
                    var aHit=Observe(report,s=>Only(s,RenderId(DrawnItem(restarted,a))),"A hit at the restored icon");
                    candidate.Post(Cancel);
                    candidate.Mouse(LeftDown,Center(DrawnItem(restarted,b)),1);
                    var bHit=Observe(report,s=>Only(s,RenderId(DrawnItem(restarted,b))),"B hit at its old loose icon");
                    candidate.Post(Cancel);
                    candidate.Mouse(LeftDown,Center(DrawnItem(boxed,a)),1);
                    var oldHit=Observe(report,s=>s.GetProperty("selected").GetArrayLength()==0,"old box icon location no longer hits A");
                    candidate.Post(Cancel);
                    Write(Path.Combine(output,"06-hit-tests.json"),new {a=aHit.GetProperty("selected"),b=bHit.GetProperty("selected"),old=oldHit.GetProperty("selected")});

                    keyboardOut=MenuMove(desk,candidate,report,restarted,a,"desktop");
                    LayoutState(keyboardOut,a,b,"desktop");
                    Check(Revision(keyboardOut)==Revision(restarted)+1,"Keyboard move out was not one commit.");
                    Write(Path.Combine(output,"07-keyboard-out.json"),keyboardOut);
                    keyboardIn=MenuMove(desk,candidate,report,keyboardOut,a,"box");
                    LayoutState(keyboardIn,a,b,"box");
                    Check(Revision(keyboardIn)==Revision(keyboardOut)+1,"Keyboard move in was not one commit.");
                    Write(Path.Combine(output,"08-keyboard-in.json"),keyboardIn);
                    CheckAgentSnapshot(desk,name,executable,output,candidate,"keyboard-in",keyboardIn);

                    var box=Bounds(BoxUI(keyboardIn).GetProperty("rect"));
                    GetClientRect(candidate.Window,out var work);
                    var spacing=keyboardIn.GetProperty("grid").GetProperty("spacing");
                    int marginX=spacing[0].GetInt32(),marginY=spacing[1].GetInt32();
                    var loose=new Point(work.R-marginX,work.B-marginY);
                    if(Contains(box,loose))loose=new Point(work.L+marginX,work.B-marginY);
                    Check(!Contains(box,loose),"No empty desktop drop point.");
                    candidate.Drag(Center(DrawnItem(keyboardIn,a)),loose);
                    returned=Observe(report,s=>Home(ModelItem(s,a))=="desktop","A mouse drop back to desktop");
                    Check(Revision(returned)==Revision(keyboardIn)+1,"A's mouse drop out was not one commit.");
                    LayoutState(returned,a,b,"desktop");
                    Check(Same(DrawnItem(returned,b).GetProperty("icon"),DrawnItem(start,b).GetProperty("icon")),"Loose B changed position in the round trip.");
                    Write(Path.Combine(output,"09-returned.json"),returned);
                    images["returned"]=candidate.Image(output,"09-returned");
                    candidate.Post(Close); candidate.ExpectExit();
                }
                var diskAfter=new[]{FileState(a),FileState(b)};
                Write(Path.Combine(output,"10-source-files.json"),diskAfter);
                Check(aBytes.SequenceEqual(File.ReadAllBytes(a))&&bBytes.SequenceEqual(File.ReadAllBytes(b)),"An A/B source file changed bytes or disappeared.");
                Check(JsonSerializer.Serialize(diskBefore)==JsonSerializer.Serialize(diskAfter),"An A/B source file changed path, attributes or timestamps.");
                string[] names=Directory.GetFileSystemEntries(fixture).Select(Path.GetFileName).OrderBy(x=>x).ToArray();
                Check(names.SequenceEqual(new[]{".self-draw-desktop-fixture",Path.GetFileName(a),Path.GetFileName(b)}),"Unexpected fixture copy or file.");
                IntPtr current=OpenInputDesktop(0,false,1);
                try {Check(DesktopName(current)==active,"The input desktop changed.");} finally {if(current!=IntPtr.Zero)CloseDesktop(current);}
                result=new {candidate=executable, pids=new[]{firstPid,secondPid}, visible_client_dpi=start.GetProperty("dpi"),
                    fixture, a, b, source_bytes_and_metadata_unchanged=true, organizer_snapshot_persisted=true,
                    mouse_round_trip=true, keyboard_round_trip=true, agent_reads_same_snapshot=true, isolated_input_desktop_unchanged=true,
                    windows_shell_open="not exercised: fixture association could open a window in the input desktop",
                    actual_window_bitmaps=Directory.GetFiles(output,"*.bmp").Select(Path.GetFileName).OrderBy(x=>x).ToArray(), images};
            } catch(Exception e){failure=e;}
            finally {
                if(previous!=IntPtr.Zero)SetThreadDesktop(previous);
                if(desk!=IntPtr.Zero)CloseDesktop(desk);
                if(input!=IntPtr.Zero)CloseDesktop(input);
            }
        });
        driver.Start();driver.Join();
        if(failure!=null)throw failure;
        return JsonSerializer.Serialize(result,EvidenceJson);
    }
}
}
