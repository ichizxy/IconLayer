// Drives the Release's app menu and common file dialog, not a test command.
// Every HWND is verified on a desktop that is never made the input desktop.
using System;
using System.IO;
using System.Linq;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Threading;

namespace DesktopDrawingEvidence {
public static partial class FixtureProbe {
    const string ChooseArtwork="更换图标…", RestoreArtwork="恢复默认图标", PickerTitle="选择图标图像";
    const uint RightDown=0x0204, RightUp=0x0205, CommandMessage=0x0111;
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr window,Enumerate enumerate,IntPtr extra);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr window);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr window);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr window);

    static bool HasItem(JsonElement state,string path)=>Data(state).GetProperty("items").EnumerateArray().Any(i=>
        String.Equals(i.GetProperty("source").GetString(),path,StringComparison.OrdinalIgnoreCase));
    static JsonElement Art(JsonElement state,string path)=>ModelItem(state,path).GetProperty("icon_override");
    static bool IsArtVerb(JsonElement state,string verb)=>state.GetProperty("last_action").TryGetProperty("verb",out var value)
        &&value.ValueKind==JsonValueKind.String&&value.GetString()==verb;
    static bool DismissedArt(JsonElement s)=>s.GetProperty("last_action").TryGetProperty("state",out var value)
        &&value.ValueKind==JsonValueKind.String&&value.GetString()=="dismissed";

    static void OpenOwnedProjectCommand(IntPtr desktop,Candidate candidate,JsonElement state,string source,string label) {
        var icon=Center(DrawnItem(state,source));
        candidate.Mouse(RightDown,icon,2); candidate.Mouse(RightUp,icon);
        var popup=Wait(()=>Unique(desktop,candidate.Pid,"#32768"),w=>w!=IntPtr.Zero&&IsWindowVisible(w),"candidate item menu");
        var rows=ReadRows(popup,candidate.Pid);
        var row=rows.Single(r=>r.enabled&&!r.submenu&&r.label==label);
        var bar=new MenuBar{Size=(uint)Marshal.SizeOf<MenuBar>()};
        Check(GetMenuBarInfo(popup,-4,0,ref bar)&&bar.Menu!=IntPtr.Zero,"Private artwork menu has no public item state.");
        int Highlight() => rows.Where(r=>{
            uint flags=GetMenuState(bar.Menu,(uint)r.position,0x400);
            return flags!=uint.MaxValue&&(flags&0x80)!=0;
        }).Select(r=>r.position).DefaultIfEmpty(-1).Single();
        var selected=Highlight();
        for(int i=0;i<=rows.Count&&selected!=row.position;++i) {
            Post(popup,candidate.Pid,KeyDown,0x28); // Down visits disabled labels too.
            selected=Wait(Highlight,p=>p>=0&&p!=selected,"advance within the verified owned menu",1200);
        }
        // Never confirm a Windows-supplied command if selection did not arrive.
        Check(selected==row.position&&row.label==label&&row.enabled,"The private menu did not highlight "+label);
        Post(popup,candidate.Pid,KeyDown,0x0d);
    }

    static IntPtr FindPicker(IntPtr desktop,uint pid)=>Wait(()=>Find(desktop,pid,"#32770")
        .Where(w=>IsWindowVisible(w)&&TitleOf(w)==PickerTitle).SingleOrDefault(),
        w=>w!=IntPtr.Zero,"isolated Windows image file picker",9000);

    static IntPtr PickerFilename(IntPtr picker,uint pid) {
        Owned(picker,pid);
        var edits=new List<IntPtr>();
        EnumChildWindows(picker,(window,_)=>{
            if(IsWindowVisible(window)&&IsWindowEnabled(window)&&ClassOf(window)=="Edit")edits.Add(window);
            return true;
        },IntPtr.Zero);
        bool KnownFilenameId(IntPtr window) {
            for(var p=window;p!=IntPtr.Zero&&p!=picker;p=GetParent(p))
                if(GetDlgCtrlID(p)==1148||GetDlgCtrlID(p)==1152)return true;
            return false;
        }
        var exact=edits.Where(KnownFilenameId).ToArray();
        if(exact.Length==1)return exact[0];
        return edits.Single(w=>ClassOf(GetParent(w))=="ComboBox");
    }

    static void CompletePicker(IntPtr desktop,Candidate candidate,string image) {
        var dialog=FindPicker(desktop,candidate.Pid);
        Owned(dialog,candidate.Pid);
        if(image==null)Post(dialog,candidate.Pid,CommandMessage,2);
        else {
            var editor=Wait(()=>{
                try { return PickerFilename(dialog,candidate.Pid); }
                catch(InvalidOperationException) { return IntPtr.Zero; }
            },w=>w!=IntPtr.Zero,"unique owned filename edit");
            Owned(editor,candidate.Pid);
            IntPtr result;
            Check(SendTextTimeout(editor,0x000c,IntPtr.Zero,image,2,1200,out result)!=IntPtr.Zero&&result!=IntPtr.Zero,
                "Unable to set the owned dialog to the exact fixture image.");
            var text=new StringBuilder(1024);
            Check(ReadTextTimeout(editor,0x000d,new IntPtr(text.Capacity),text,2,1200,out result)!=IntPtr.Zero&&text.ToString()==image,
                "Verified edit did not read back the exact absolute fixture path.");
            var accept=GetDlgItem(dialog,1);
            Owned(accept,candidate.Pid);
            Check(ClassOf(accept)=="Button"&&IsWindowEnabled(accept)&&IsWindowVisible(accept),"No verified enabled Open button.");
            Check(PostMessage(dialog,CommandMessage,new IntPtr(1),accept),"Could not submit the owned file dialog.");
        }
        Wait(()=>IsWindowVisible(dialog),visible=>!visible,"owned file picker closed");
    }

    static byte[] WriteArtworkFixture(string output, uint first, uint second) {
        // BMP with two solid, asymmetric fields. Exact colors survive scaler
        // inspection, unlike a label or a normal Shell item icon.
        const int width=48,height=32,payload=width*height*4;
        using(var stream=new BinaryWriter(File.Open(output,FileMode.CreateNew))) {
            stream.Write((ushort)0x4d42);stream.Write(54+payload);stream.Write(0);stream.Write(54);
            stream.Write(40);stream.Write(width);stream.Write(-height);stream.Write((ushort)1);stream.Write((ushort)32);
            stream.Write(0);stream.Write(payload);for(int i=0;i<4;++i)stream.Write(0);
            for(int y=0;y<height;++y)for(int x=0;x<width;++x)
                stream.Write(x<(y<8?32:24)?first:second);
        }
        return File.ReadAllBytes(output);
    }
    static string CheckImportedAsset(string layout,JsonElement stage,string item,byte[] artwork) {
        var token=Art(stage,item).GetString();
        Check(token!=null&&token==Path.GetFileName(token)&&token.StartsWith("art-",StringComparison.Ordinal),"Stored art is not a managed resource name.");
        var asset=Path.Combine(Path.ChangeExtension(layout,"icons"),token);
        Check(File.ReadAllBytes(asset).SequenceEqual(artwork),"Managed artwork differs from the sample selected in the real dialog.");
        var saved=OSState(layout).GetProperty("layout");
        var id=ModelItem(stage,item).GetProperty("id").GetString();
        Check(saved.GetProperty("revision").GetInt64()==Revision(stage)&&saved.GetProperty("icons").GetProperty(id).GetString()==token,
            "Persisted artwork token differs from the live Snapshot.");
        return asset;
    }

    public static string RunOrganizerM2Artwork(string exe,string fixture,string output) {
        object outcome=null; Exception failure=null;
        var driver=new Thread(()=>{
            IntPtr previous=GetThreadDesktop(GetCurrentThreadId()), input=IntPtr.Zero, desktop=IntPtr.Zero;
            string name="DesktopDrawing.M2Artwork."+Guid.NewGuid().ToString("N");
            try {
                input=OpenInputDesktop(0,false,1);
                string active=DesktopName(input);
                desktop=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x00cf,IntPtr.Zero);
                Check(desktop!=IntPtr.Zero&&DesktopName(desktop)==name&&name!=active&&SetThreadDesktop(desktop),"Could not verify a non-input test desktop.");
                SetThreadDpiAwarenessContext(new IntPtr(-4));
                string layout=Path.Combine(output,"layout.json"), report=Path.Combine(output,"first-inspect.json");
                string a=Path.Combine(fixture,"A-artwork.txt"), b=Path.Combine(fixture,"B-control.txt");
                string warm=Path.Combine(fixture,"picked-warm.bmp"), cool=Path.Combine(fixture,"picked-cool.bmp");
                File.WriteAllText(Path.Combine(fixture,".self-draw-desktop-fixture"),"self-draw-desktop-fixture-v1");
                File.WriteAllText(a,"M2 artwork, this source must remain unchanged.\r\n");
                File.WriteAllText(b,"M2 control, no artwork should be applied.\r\n");
                var aBytes=File.ReadAllBytes(a); var bBytes=File.ReadAllBytes(b);
                var diskBefore=new[]{FileState(a),FileState(b)};
                var warmBytes=WriteArtworkFixture(warm,0xffeb2b42,0xfffa9230);
                var coolBytes=WriteArtworkFixture(cool,0xff18ba75,0xff245af5);
                File.WriteAllBytes(Path.Combine(output,"fixture-warm.bmp"),warmBytes);
                File.WriteAllBytes(Path.Combine(output,"fixture-cool.bmp"),coolBytes);
                var pids=new List<uint>(); string firstAsset,secondAsset;
                JsonElement placed,restored;

                using(var candidate=new Candidate(desktop,name,exe,output,output,"first",
                    "--preview","--fixture",fixture,"--inspect",report,"--layout-state",layout)) {
                    candidate.FindWindow(); pids.Add(candidate.Pid);
                    var initial=Observe(report,s=>HasItem(s,a)&&HasItem(s,b),"two untouched source samples");
                    Check(Art(initial,a).ValueKind==JsonValueKind.Null&&Art(initial,b).ValueKind==JsonValueKind.Null,"Fresh fixture unexpectedly has artwork.");
                    OpenOwnedProjectCommand(desktop,candidate,initial,a,ChooseArtwork);
                    CompletePicker(desktop,candidate,null);
                    var cancelled=Observe(report,DismissedArt,"cancelled image picker");
                    Check(Same(Data(initial),Data(cancelled)),"Cancelling changed Snapshot or revision.");
                    var assets=Path.ChangeExtension(layout,"icons");
                    Check(!Directory.Exists(assets)||!Directory.EnumerateFileSystemEntries(assets).Any(),"Cancel leaked a managed artwork file.");
                    Write(Path.Combine(output,"01-cancelled.json"),cancelled);

                    OpenOwnedProjectCommand(desktop,candidate,cancelled,a,ChooseArtwork);
                    CompletePicker(desktop,candidate,warm);
                    var loose=Observe(report,s=>IsArtVerb(s,"set-icon")&&Art(s,a).ValueKind==JsonValueKind.String,"warm artwork applied to loose A");
                    Check(Revision(loose)==Revision(initial)+1&&Home(ModelItem(loose,a))=="desktop","Picking artwork changed loose ownership or committed more than once.");
                    firstAsset=CheckImportedAsset(layout,loose,a,warmBytes);
                    Write(Path.Combine(output,"02-loose-art.json"),loose);

                    candidate.Click(Middle(Bounds(loose.GetProperty("organizer_ui").GetProperty("create"))));
                    var box=Observe(report,s=>Data(s).GetProperty("boxes").GetArrayLength()==1,"box for A");
                    candidate.Drag(Center(DrawnItem(box,a)),Middle(Bounds(BoxUI(box).GetProperty("body"))));
                    var boxed=Observe(report,s=>Home(ModelItem(s,a))=="box","A entered the box");
                    Check(Same(Art(boxed,a),Art(loose,a)),"Moving A lost its artwork.");
                    OpenOwnedProjectCommand(desktop,candidate,boxed,a,ChooseArtwork);
                    CompletePicker(desktop,candidate,cool);
                    placed=Observe(report,s=>Revision(s)>Revision(boxed)&&IsArtVerb(s,"set-icon"),"different artwork applied to boxed A");
                    Check(Revision(placed)==Revision(boxed)+1&&Same(ModelItem(placed,b),ModelItem(initial,b))
                        &&Same(DrawnItem(placed,b).GetProperty("icon"),DrawnItem(initial,b).GetProperty("icon")),"Boxed replacement changed B or committed more than once.");
                    secondAsset=CheckImportedAsset(layout,placed,a,coolBytes);
                    Check(firstAsset!=secondAsset,"Replacement did not create an independent managed asset.");
                    Write(Path.Combine(output,"03-boxed-art.json"),placed);
                    CheckAgentSnapshot(desktop,name,exe,output,candidate,"boxed-art",placed);
                    candidate.Post(Close); candidate.ExpectExit();
                }

                // Only the two exact test-created art sources; A and B stay put.
                File.Delete(warm); File.Delete(cool);
                report=Path.Combine(output,"restart-inspect.json");
                using(var candidate=new Candidate(desktop,name,exe,output,output,"restart",
                    "--preview","--fixture",fixture,"--inspect",report,"--layout-state",layout)) {
                    candidate.FindWindow(); pids.Add(candidate.Pid);
                    var restarted=Observe(report,s=>HasItem(s,a)&&HasItem(s,b),"boxed artwork read on restart");
                    Check(Revision(restarted)==Revision(placed)&&Same(ModelItem(restarted,a),ModelItem(placed,a))
                        &&Same(ModelItem(restarted,b),ModelItem(placed,b))&&Same(BoxUI(restarted),BoxUI(placed)),"Restart after deleting source artwork changed the boxed visual or model.");
                    Check(!HasItem(restarted,warm)&&!HasItem(restarted,cool),"A removed source art file remained in the fresh catalog.");
                    Check(CheckImportedAsset(layout,restarted,a,coolBytes)==secondAsset,"Restart lost the managed asset.");
                    Write(Path.Combine(output,"04-boxed-art-restarted.json"),restarted);
                    OpenOwnedProjectCommand(desktop,candidate,restarted,a,RestoreArtwork);
                    restored=Observe(report,s=>IsArtVerb(s,"restore-icon")&&Art(s,a).ValueKind==JsonValueKind.Null,"default artwork restored by the menu");
                    Check(Revision(restored)==Revision(restarted)+1&&Home(ModelItem(restored,a))=="box"&&Same(BoxUI(restored),BoxUI(restarted)),
                        "Restoring the default artwork changed A's home or geometry.");
                    var saved=OSState(layout).GetProperty("layout");
                    Check(!saved.GetProperty("icons").TryGetProperty(ModelItem(restored,a).GetProperty("id").GetString(),out _),"Default artwork has a ghost disk reference.");
                    Write(Path.Combine(output,"05-default.json"),restored);
                    candidate.Post(Close); candidate.ExpectExit();
                }

                report=Path.Combine(output,"default-restart-inspect.json");
                using(var candidate=new Candidate(desktop,name,exe,output,output,"default-restart",
                    "--preview","--fixture",fixture,"--inspect",report,"--layout-state",layout)) {
                    candidate.FindWindow(); pids.Add(candidate.Pid);
                    var final=Observe(report,s=>HasItem(s,a)&&HasItem(s,b),"default survives fresh startup");
                    Check(Same(Data(final),Data(restored))&&Same(BoxUI(final),BoxUI(restored)),"Restored default changed after a second restart.");
                    Check(!File.Exists(firstAsset)&&!File.Exists(secondAsset),"Inactive art assets remained after undo history expired on restart.");
                    Write(Path.Combine(output,"06-default-restarted.json"),final);
                    OpenOwnedProjectCommand(desktop,candidate,final,a,"移出盒子");
                    var released=Observe(report,s=>IsArtVerb(s,"release")&&Home(ModelItem(s,a))=="desktop","menu releases A rather than deleting it");
                    Check(Revision(released)==Revision(final)+1&&Same(ModelItem(released,b),ModelItem(final,b)),"Remove from box unexpectedly affected B.");
                    Check(File.Exists(a)&&File.Exists(b),"Remove from box deleted a physical source.");
                    Write(Path.Combine(output,"07-released-source-retained.json"),released);
                    candidate.Post(Close); candidate.ExpectExit();
                }

                Check(pids.Distinct().Count()==3,"Expected three successive executions of the same release.");
                Check(File.ReadAllBytes(a).SequenceEqual(aBytes)&&File.ReadAllBytes(b).SequenceEqual(bBytes)
                    && JsonSerializer.Serialize(new[]{FileState(a),FileState(b)})==JsonSerializer.Serialize(diskBefore),"Project A/B disk source changed.");
                IntPtr current=OpenInputDesktop(0,false,1);
                try {Check(DesktopName(current)==active,"The input desktop changed during artwork validation.");}
                finally {if(current!=IntPtr.Zero)CloseDesktop(current);}
                outcome=new {candidate=exe,private_pids=pids,sources_unchanged=diskBefore,picker_cancelled_without_commit=true,
                    picker_accepted_for_loose_and_boxed=true,managed_assets=new[]{firstAsset,secondAsset},deleted_image_sources=new[]{warm,cool},
                    art_preserved_without_import_sources=true,
                    restored_default_and_reloaded=true,unreferenced_managed_assets_reclaimed=true,menu_remove_preserved_disk=true,
                    pixels="Use the separately validated production layered frame; inactive opaque preview has no PrintWindow pixels."};
            } catch(Exception error) {failure=error;}
            finally {
                if(previous!=IntPtr.Zero)SetThreadDesktop(previous);
                if(desktop!=IntPtr.Zero)CloseDesktop(desktop);
                if(input!=IntPtr.Zero)CloseDesktop(input);
            }
        });
        driver.Start(); driver.Join();
        if(failure!=null)throw failure;
        return JsonSerializer.Serialize(outcome,EvidenceJson);
    }
}
}
