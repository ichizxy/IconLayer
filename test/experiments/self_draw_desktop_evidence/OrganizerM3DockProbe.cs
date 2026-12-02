// Black-box M3 flow through the real window, native menus and Agent endpoint.
using System;
using System.IO;
using System.Linq;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Threading;

namespace DesktopDrawingEvidence {
public static partial class FixtureProbe {
    static JsonElement Container(JsonElement state,long id)=>Data(state).GetProperty("boxes").EnumerateArray()
        .Single(row=>row.GetProperty("id").GetInt64()==id);
    static JsonElement BoxGeometry(JsonElement state,long id)=>state.GetProperty("organizer_ui").GetProperty("boxes").EnumerateArray()
        .Single(row=>row.GetProperty("id").GetInt64()==id);
    static JsonElement DockGeometry(JsonElement state,long id)=>state.GetProperty("organizer_ui").GetProperty("docks").EnumerateArray()
        .Single(row=>row.GetProperty("id").GetInt64()==id);
    static string StableId(JsonElement state,string path)=>ModelItem(state,path).GetProperty("id").GetString();
    static JsonElement DockTile(JsonElement state,long id,string item)=>DockGeometry(state,id).GetProperty("tiles").EnumerateArray()
        .Single(row=>row.GetProperty("key").TryGetProperty("item",out var k)&&k.GetString()==item);
    static bool IsForm(JsonElement state,long id,string form)=>Container(state,id).GetProperty("form").GetString()==form;
    static bool InHome(JsonElement state,string path,long box)=>Home(ModelItem(state,path))=="box"
        &&ModelItem(state,path).GetProperty("home").GetProperty("box_id").GetInt64()==box;

    static (IntPtr Window,IntPtr Menu,List<MenuRow> Rows) WaitDockMenu(IntPtr desktop,Candidate candidate,string name) => Wait(()=>{
        var h=Unique(desktop,candidate.Pid,"#32768");
        if(h==IntPtr.Zero||!IsWindowVisible(h))return (IntPtr.Zero,IntPtr.Zero,(List<MenuRow>)null);
        try {
            var rows=ReadRows(h,candidate.Pid);
            var bar=new MenuBar{Size=(uint)Marshal.SizeOf<MenuBar>()};
            if(rows.Count(r=>r.label==name&&r.enabled&&!r.submenu)==1&&GetMenuBarInfo(h,-4,0,ref bar)&&bar.Menu!=IntPtr.Zero)
                return (h,bar.Menu,rows);
        } catch(InvalidOperationException) { }
        return (IntPtr.Zero,IntPtr.Zero,(List<MenuRow>)null);
    },m=>m.Item1!=IntPtr.Zero,"owned Dock menu containing "+name);

    static void ChooseDockMenu(IntPtr desktop,Candidate candidate,string label) {
        var (h,menu,rows)=WaitDockMenu(desktop,candidate,label);
        var target=rows.Single(r=>r.enabled&&!r.submenu&&r.label==label);
        int Active() => rows.Where(row=>{
            var flags=GetMenuState(menu,(uint)row.position,0x400);
            return flags!=uint.MaxValue&&(flags&0x80)!=0;
        }).Select(row=>row.position).DefaultIfEmpty(-1).Single();
        var current=Active();
        for(int i=0;i<=rows.Count&&current!=target.position;++i) {
            Post(h,candidate.Pid,KeyDown,0x28);
            current=Wait(Active,p=>p>=0&&p!=current,"highlight in private Dock menu",1200);
        }
        Check(current==target.position,"Refusing to activate an unverified Dock command.");
        Post(h,candidate.Pid,KeyDown,0x0d);
    }

    static void DockTileMenu(Candidate candidate,JsonElement state,long dock,string item) {
        var at=Middle(Bounds(DockTile(state,dock,item).GetProperty("hit")));
        candidate.Mouse(RightDown,at,2); candidate.Mouse(RightUp,at);
    }

    static JsonElement DockAgent(IntPtr desktop,string name,string executable,string output,Candidate preview,
        string label,long revision,object command,bool expected=true) {
        var request=JsonSerializer.Serialize(new {version=1,op="commit",if_revision=revision,command});
        var result="agent-"+label;
        using(var cli=new Candidate(desktop,name,executable,output,output,result,"--organizer",request,"--preview-pid",preview.Pid.ToString())) {
            bool normal=true;
            try { cli.ExpectExit(); } catch(InvalidOperationException) when(!expected) { normal=false; }
            Check(normal==expected,"Unexpected Agent exit status for "+label);
        }
        var proof=OSState(Path.Combine(output,result+"-stdout.txt"));
        Check(proof.ValueKind==JsonValueKind.Object&&proof.GetProperty("ok").GetBoolean()==expected,"Unexpected Agent response for "+label);
        if(expected)Check(proof.GetProperty("snapshot").GetProperty("revision").GetInt64()==revision+1,"Setup did not use one revision: "+label);
        return proof;
    }

    static JsonElement SettledDock(Candidate window,string report,Point neutral,long version,long dock,Func<JsonElement,bool> rendered=null) {
        window.Mouse(Move,neutral);
        // Inspect is published by input/timer handling; raster installation
        // itself is deferred to WM_PAINT. Refresh the report after that paint.
        return Wait(()=>{
            if(rendered!=null) {
                UpdateWindow(window.Window);
                window.Mouse(Move,neutral);
            }
            return OSState(report);
        },s=>s.ValueKind==JsonValueKind.Object&&Revision(s)>=version
            &&!s.GetProperty("organizer_ui").GetProperty("animation_timer_active").GetBoolean()
            &&DockGeometry(s,dock).GetProperty("hovered").ValueKind==JsonValueKind.Null
            &&(rendered==null||rendered(s)),
            "resting Dock geometry");
    }

    static bool SharedArtwork(JsonElement s,long dock,string path,string key)=>DrawnItem(s,path).GetProperty("artwork_rendered").GetBoolean()
        &&DockTile(s,dock,key).GetProperty("artwork_rendered").GetBoolean();

    static void MixedTiles(JsonElement state,long id,string owned,string firstPin,string lastPin) {
        var view=Container(state,id);
        var tiles=view.GetProperty("tiles").EnumerateArray().ToArray();
        Check(view.GetProperty("members").EnumerateArray().Select(v=>v.GetString()).SequenceEqual(new[]{owned}),"Pin changed the original box membership.");
        Check(tiles.Length==4&&tiles[0].GetProperty("item").GetString()==owned&&!tiles[0].GetProperty("pinned").GetBoolean()
            &&tiles[1].GetProperty("kind").GetString()=="separator"
            &&tiles[2].GetProperty("item").GetString()==firstPin&&tiles[2].GetProperty("pinned").GetBoolean()
            &&tiles[3].GetProperty("item").GetString()==lastPin&&tiles[3].GetProperty("pinned").GetBoolean(),"Mixed owner / divider / pins are not in the selected order.");
    }

    static void VisibleDockOrder(JsonElement state,long id,string owned,string firstPin,string lastPin) {
        var tiles=DockGeometry(state,id).GetProperty("tiles").EnumerateArray().ToArray();
        Check(tiles.Length==4&&tiles[0].GetProperty("key").GetProperty("item").GetString()==owned
            &&tiles[1].GetProperty("key").GetProperty("kind").GetString()=="separator"
            &&tiles[2].GetProperty("key").GetProperty("item").GetString()==firstPin
            &&tiles[3].GetProperty("key").GetProperty("item").GetString()==lastPin,"Painted order differs from the model tiles.");
        var hit=tiles.Select(tile=>Bounds(tile.GetProperty("hit"))).ToArray();
        Check(hit.Zip(hit.Skip(1),(l,r)=>l.R<=r.L).All(v=>v),"Adjacent Dock hit slots overlap.");
        foreach(var tile in tiles.Where(v=>v.GetProperty("key").GetProperty("kind").GetString()=="item")) {
            var target=Bounds(tile.GetProperty("hit"));
            var icon=Bounds(tile.GetProperty("icon"));
            Check(Contains(target,Middle(icon)),"The Dock icon center misses its own hit box.");
        }
    }

    public static string RunOrganizerM3Dock(string exe,string fixture,string output) {
        object result=null; Exception failure=null;
        var thread=new Thread(()=>{
            IntPtr old=GetThreadDesktop(GetCurrentThreadId()),input=IntPtr.Zero,desktop=IntPtr.Zero;
            string name="DesktopDrawing.M3Dock."+Guid.NewGuid().ToString("N");
            try {
                input=OpenInputDesktop(0,false,1);
                var inputName=DesktopName(input);
                desktop=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x00cf,IntPtr.Zero);
                Check(desktop!=IntPtr.Zero&&DesktopName(desktop)==name&&name!=inputName&&SetThreadDesktop(desktop),"Could not verify a private non-input desktop.");
                SetThreadDpiAwarenessContext(new IntPtr(-4));
                string layout=Path.Combine(output,"layout.json"), report=Path.Combine(output,"inspect-first.json");
                string a=Path.Combine(fixture,"A-owner.txt"), b=Path.Combine(fixture,"B-other-box.txt"), c=Path.Combine(fixture,"C-loose.txt");
                string picture=Path.Combine(fixture,"sample-artwork.bmp");
                File.WriteAllText(Path.Combine(fixture,".self-draw-desktop-fixture"),"self-draw-desktop-fixture-v1");
                var sources=new[]{a,b,c};
                foreach(var source in sources)File.WriteAllText(source,"M3 disposable source: "+Path.GetFileName(source));
                var bytes=sources.Select(File.ReadAllBytes).ToArray();
                var files=sources.Select(FileState).ToArray();
                var pixels=WriteArtworkFixture(picture,0xfff26f30,0xff424ce2);
                const string launcherTitle="启动 Dock 样例", xTitle="保留 X";
                Point neutral;
                long launchId,xId;
                JsonElement docked,originalBox,xBox;
                string idA,idB,idC;
                var pids=new List<uint>();
                using(var app=new Candidate(desktop,name,exe,output,output,"first","--preview","--fixture",fixture,"--inspect",report,"--layout-state",layout)) {
                    app.FindWindow(); pids.Add(app.Pid);
                    var initial=Observe(report,s=>sources.All(path=>HasItem(s,path)),"owned fixture and M3 workspace");
                    idA=StableId(initial,a);idB=StableId(initial,b);idC=StableId(initial,c);
                    Check(GetClientRect(app.Window,out var area),"Cannot read the private working area.");
                    int dpi=initial.GetProperty("dpi").GetInt32(),width=(area.R-area.L)*96/dpi,height=(area.B-area.T)*96/dpi;
                    Check(width>=770&&height>=470,"M3 evidence needs a work area at least 770×470 DIP to show both boxes.");
                    int x=(width-640)/2,y=(height-280)/3;
                    var left=DockAgent(desktop,name,exe,output,app,"create-launcher",Revision(initial),
                        new {kind="add_box",title=launcherTitle,bounds=new {x,y,width=300,height=260}});
                    launchId=left.GetProperty("snapshot").GetProperty("boxes")[0].GetProperty("id").GetInt64();
                    DockAgent(desktop,name,exe,output,app,"create-x",Revision(initial)+1,
                        new {kind="add_box",title=xTitle,bounds=new {x=x+340,y,width=300,height=260}});
                    var boxes=Observe(report,s=>Data(s).GetProperty("boxes").GetArrayLength()==2,"two distinct drawn boxes");
                    xId=Data(boxes).GetProperty("boxes").EnumerateArray().Single(row=>row.GetProperty("title").GetString()==xTitle).GetProperty("id").GetInt64();
                    originalBox=BoxGeometry(boxes,launchId).GetProperty("rect"); xBox=BoxGeometry(boxes,xId).GetProperty("rect");
                    neutral=new Point(area.L+20,area.B-28);

                    app.Drag(Center(DrawnItem(boxes,a)),Middle(Bounds(BoxGeometry(boxes,launchId).GetProperty("body"))));
                    var primaryA=Observe(report,s=>InHome(s,a,launchId),"mouse places A in the launcher box");
                    app.Drag(Center(DrawnItem(primaryA,b)),Middle(Bounds(BoxGeometry(primaryA,xId).GetProperty("body"))));
                    var primary=Observe(report,s=>InHome(s,b,xId),"mouse places B in X");
                    Write(Path.Combine(output,"01-two-homes.json"),primary);

                    app.Click(Middle(Bounds(BoxGeometry(primary,launchId).GetProperty("menu"))));
                    ChooseDockMenu(desktop,app,"转为 Dock");
                    var converted=Observe(report,s=>IsForm(s,launchId,"dock")&&DockGeometry(s,launchId).GetProperty("expanded").GetBoolean(),"box turns into its own Dock");
                    Check(InHome(converted,a,launchId)&&InHome(converted,b,xId)&&Same(xBox,BoxGeometry(converted,xId).GetProperty("rect")),"Conversion changed another box or either main home.");
                    Write(Path.Combine(output,"02-box-to-dock.json"),converted);

                    // Drop onto the verified end of the Dock, not the folder icon of X.
                    app.Drag(Center(DrawnItem(converted,b)),Middle(Bounds(DockGeometry(converted,launchId).GetProperty("menu"))));
                    var pinB=Observe(report,s=>Revision(s)>Revision(converted)&&Container(s,launchId).GetProperty("tiles").GetArrayLength()==2,"mouse drop pins B in Dock without moving it from X");
                    Check(InHome(pinB,b,xId)&&InHome(pinB,a,launchId),"Dropping into the Dock changed either main home.");
                    DockTileMenu(app,pinB,launchId,idB);
                    ChooseDockMenu(desktop,app,"在前面添加分隔线");
                    var divider=Observe(report,s=>Revision(s)>Revision(pinB)&&Container(s,launchId).GetProperty("tiles").GetArrayLength()==3,"native Dock menu inserts a divider");

                    app.Mouse(LeftDown,Center(DrawnItem(divider,c)),1);
                    Observe(report,s=>Only(s,RenderId(DrawnItem(divider,c))),"only loose C selected");
                    app.Post(Cancel);
                    var pinC=app.Shortcut(0x44,()=>{
                        ChooseDockMenu(desktop,app,"固定所选项目…");
                        ChooseDockMenu(desktop,app,launcherTitle);
                        return Observe(report,s=>Revision(s)>Revision(divider)&&Container(s,launchId).GetProperty("tiles").GetArrayLength()==4,"Ctrl+Shift+D pins loose C");
                    },shift:true);
                    Check(Home(ModelItem(pinC,c))=="desktop","Keyboard pin took C off the loose desktop.");
                    DockTileMenu(app,pinC,launchId,idB);
                    ChooseDockMenu(desktop,app,"移到末尾");
                    var order=Observe(report,s=>Revision(s)>Revision(pinC),"native tile menu reorders B");
                    order=SettledDock(app,report,neutral,Revision(order),launchId);
                    MixedTiles(order,launchId,idA,idC,idB); VisibleDockOrder(order,launchId,idA,idC,idB);
                    Write(Path.Combine(output,"03-pin-and-order.json"),order);

                    DockTileMenu(app,order,launchId,idB);
                    ChooseDockMenu(desktop,app,ChooseArtwork);
                    CompletePicker(desktop,app,picture);
                    var picked=Observe(report,s=>Revision(s)>Revision(order)&&Art(s,b).ValueKind==JsonValueKind.String,"the Dock tile selected a real artwork file");
                    UpdateWindow(app.Window);
                    docked=SettledDock(app,report,neutral,Revision(picked),launchId,s=>SharedArtwork(s,launchId,b,idB));
                    CheckImportedAsset(layout,docked,b,pixels);
                    Write(Path.Combine(output,"04-shared-artwork.json"),docked);

                    // Attempt to steal the original rectangle from the converted box.
                    DockAgent(desktop,name,exe,output,app,"x-cannot-steal-reserved-rectangle",Revision(docked),
                        new {kind="set_box_bounds",id=xId,bounds=Container(docked,launchId).GetProperty("bounds")},false);
                    CheckAgentSnapshot(desktop,name,exe,output,app,"reserved-rectangle-and-dock",docked);
                    var saved=OSState(layout).GetProperty("layout");
                    Check(saved.GetProperty("revision").GetInt64()==Revision(docked)
                        &&Same(saved.GetProperty("boxes").GetProperty(launchId.ToString()),Container(docked,launchId)),"Saved container differs from the actual Dock.");
                    Write(Path.Combine(output,"05-layout-before-restart.json"),OSState(layout));
                    app.Post(Close);app.ExpectExit();
                }

                report=Path.Combine(output,"inspect-restarted.json");
                using(var app=new Candidate(desktop,name,exe,output,output,"restarted","--preview","--fixture",fixture,"--inspect",report,"--layout-state",layout)) {
                    app.FindWindow(); pids.Add(app.Pid);
                    Observe(report,s=>IsForm(s,launchId,"dock"),"Dock restored as the same container after restart");
                    UpdateWindow(app.Window);
                    var reloaded=SettledDock(app,report,neutral,Revision(docked),launchId,s=>SharedArtwork(s,launchId,b,idB));
                    Write(Path.Combine(output,"06-restarted-dock.json"),reloaded);
                    Check(Same(Data(reloaded),Data(docked))&&Same(reloaded.GetProperty("organizer_ui"),docked.GetProperty("organizer_ui")),"Restart changed Dock geometry, references or ownership.");
                    MixedTiles(reloaded,launchId,idA,idC,idB); VisibleDockOrder(reloaded,launchId,idA,idC,idB);
                    CheckAgentSnapshot(desktop,name,exe,output,app,"restart-identical-geometry",reloaded);
                    app.Click(Middle(Bounds(DockGeometry(reloaded,launchId).GetProperty("menu"))));
                    ChooseDockMenu(desktop,app,"转为盒子");
                    app.Mouse(Move,neutral);
                    var returned=Observe(report,s=>IsForm(s,launchId,"box")
                        &&!s.GetProperty("organizer_ui").GetProperty("animation_timer_active").GetBoolean(),"Dock returned through its user menu");
                    MixedTiles(returned,launchId,idA,idC,idB);
                    Check(Revision(returned)==Revision(reloaded)+1&&InHome(returned,a,launchId)&&InHome(returned,b,xId)
                        &&Home(ModelItem(returned,c))=="desktop"&&Same(originalBox,BoxGeometry(returned,launchId).GetProperty("rect"))
                        &&Same(xBox,BoxGeometry(returned,xId).GetProperty("rect")),"Return did not recover the original box rectangle and leave X in place.");
                    var decor=BoxGeometry(returned,launchId).GetProperty("decorations");
                    Check(decor.GetArrayLength()==3&&decor[0].GetProperty("key").GetProperty("kind").GetString()=="separator"
                        &&decor[1].GetProperty("key").GetProperty("item").GetString()==idC&&decor[2].GetProperty("key").GetProperty("item").GetString()==idB,
                        "The converted-back box lost or reordered the separator and reference decorations.");
                    var ui=returned.GetProperty("organizer_ui");
                    var legacyCreate=ui.GetProperty("create");
                    Check(ui.GetProperty("docks").GetArrayLength()==0
                        &&(legacyCreate.ValueKind!=JsonValueKind.Array||!Contains(Bounds(legacyCreate),neutral))
                        &&(!ui.TryGetProperty("overflow_control",out var overflow)||overflow.ValueKind!=JsonValueKind.Array||!Contains(Bounds(overflow),neutral))
                        &&ui.GetProperty("boxes").EnumerateArray().All(row=>!Contains(Bounds(row.GetProperty("rect")),neutral))
                        &&returned.GetProperty("items").EnumerateArray().All(row=>!Contains(Bounds(row.GetProperty("hit_icon")),neutral)
                            &&!Contains(Bounds(row.GetProperty("hit_label")),neutral)),"The reserved M4 replay point was not actually blank.");
                    CheckAgentSnapshot(desktop,name,exe,output,app,"after-return-to-box",returned);
                    Write(Path.Combine(output,"07-returned-to-box.json"),returned);
                    app.Post(Close);app.ExpectExit();
                }

                Check(pids.Distinct().Count()==2&&sources.Select(FileState).Select(v=>JsonSerializer.Serialize(v))
                    .SequenceEqual(files.Select(v=>JsonSerializer.Serialize(v)))&&sources.Select(File.ReadAllBytes).Zip(bytes,(l,r)=>l.SequenceEqual(r)).All(v=>v),"A/B/C source files or the expected process lifecycle changed.");
                IntPtr current=OpenInputDesktop(0,false,1);
                try {Check(DesktopName(current)==inputName,"The input desktop changed.");} finally {if(current!=IntPtr.Zero)CloseDesktop(current);}
                result=new {candidate=exe,pids,source_files_unchanged=files,fixture,container=launchId,other_box=xId,
                    ui_convert_both_ways=true,mouse_drop_is_pin_only=true,keyboard_pin_is_pin_only=true,separator_pin_order_kept=true,
                    shared_artwork_raster=true,original_rectangle_reserved_and_recovered=true,agent_snapshot_and_geometry_match_after_restart=true,
                    untouched_blank_point_client=new[]{neutral.X,neutral.Y},physical_input_or_explorer_takeover=false};
            } catch(Exception error) { failure=error; }
            finally {
                if(old!=IntPtr.Zero)SetThreadDesktop(old);
                if(desktop!=IntPtr.Zero)CloseDesktop(desktop);
                if(input!=IntPtr.Zero)CloseDesktop(input);
            }
        });
        thread.Start();thread.Join();
        if(failure!=null)throw failure;
        return JsonSerializer.Serialize(result,EvidenceJson);
    }
}
}
