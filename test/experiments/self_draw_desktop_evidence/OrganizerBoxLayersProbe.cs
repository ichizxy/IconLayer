// Actual Release HWND input on a non-input desktop; no Shell/tray or device input.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;

namespace DesktopDrawingEvidence {
public static partial class FixtureProbe {
    static string BoxBackground(JsonElement s)=>Box(s).GetProperty("background").GetString();
    static Rect Overlap(Rect a,Rect b)=>new Rect{L=Math.Max(a.L,b.L),T=Math.Max(a.T,b.T),R=Math.Min(a.R,b.R),B=Math.Min(a.B,b.B)};
    static bool Positive(Rect r)=>r.L<r.R&&r.T<r.B;

    static (IntPtr Hwnd,IntPtr Menu,List<MenuRow> Rows) PanelMenu(IntPtr desktop,Candidate app,string target) {
        return Wait(()=>{
            foreach(var h in Find(desktop,app.Pid,"#32768").Where(IsWindowVisible)) {
                try {
                    var rows=ReadRows(h,app.Pid);
                    var info=new MenuBar{Size=(uint)System.Runtime.InteropServices.Marshal.SizeOf<MenuBar>()};
                    if(rows.Count(r=>r.enabled&&r.label.Replace("&","")==target)==1
                        &&GetMenuBarInfo(h,-4,0,ref info)&&info.Menu!=IntPtr.Zero) return (h,info.Menu,rows);
                } catch(InvalidOperationException) {}
            }
            return (IntPtr.Zero,IntPtr.Zero,(List<MenuRow>)null);
        },route=>route.Item1!=IntPtr.Zero,"private box menu containing "+target,4000);
    }

    static void PanelMenuInvoke(IntPtr desktop,Candidate app,string target) {
        var (h,menu,rows)=PanelMenu(desktop,app,target);
        var expected=rows.Single(r=>r.enabled&&r.label.Replace("&","")==target);
        int Active()=>rows.Where(r=>{
            var flags=GetMenuState(menu,(uint)r.position,0x400);
            return flags!=uint.MaxValue&&(flags&0x80)!=0;
        }).Select(r=>r.position).DefaultIfEmpty(-1).Single();
        var at=Active();
        for(int i=0;i<=rows.Count&&at!=expected.position;++i) {
            Post(h,app.Pid,KeyDown,0x28);
            if(rows.Count(r=>r.enabled)>1||at<0)
                at=Wait(Active,r=>r>=0&&r!=at,"highlight the selected private box menu row",1200);
        }
        Check(at==expected.position,"Refusing to activate an unverified menu row.");
        Post(h,app.Pid,KeyDown,expected.submenu?0x27:0x0d);
    }

    static JsonElement SetBoxMenuBackground(IntPtr desktop,Candidate app,string report,JsonElement old,string mode,string label,string output) {
        app.Click(Middle(Bounds(BoxUI(old).GetProperty("menu"))));
        var menu=PanelMenu(desktop,app,"背景…");
        Capture(menu.Hwnd,app.Pid,Path.Combine(output,"menu-"+mode+"-"+Revision(old)+".bmp"),true);
        PanelMenuInvoke(desktop,app,"背景…");
        var colors=PanelMenu(desktop,app,label);
        var choices=colors.Rows.Select(r=>r.label.Replace("&","")).ToArray();
        Check(new[]{"透明","半透明","不透明"}.All(want=>choices.Count(s=>s==want)==1),"Background choices are not present exactly once.");
        PanelMenuInvoke(desktop,app,label);
        return Observe(report,s=>BoxBackground(s)==mode&&BoxUI(s).GetProperty("background").GetString()==mode,
            "apply background "+mode);
    }

    static Point BareInterior(Rect body,params Rect[] excluded) {
        for(int y=body.B-15;y>=body.T+12;y-=7)
            for(int x=body.R-25;x>=body.L+12;x-=7) {
                var p=new Point(x,y);
                if(!excluded.Any(r=>Contains(r,p)))return p;
            }
        throw new InvalidOperationException("No verified blank inside the test box.");
    }

    static void ClearBoxFixtureSelection(Candidate app,string report,Point neutral) {
        Check(BlankAt(OSState(report),neutral),"The neutral point is no longer genuine blank.");
        app.Click(neutral);
        Observe(report,s=>s.GetProperty("selected").GetArrayLength()==0,"clear earlier selection");
    }

    static void HitAt(Candidate app,string report,Point neutral,Point p,int expected,string label) {
        ClearBoxFixtureSelection(app,report,neutral);
        app.Mouse(LeftDown,p,1);
        Observe(report,s=>Only(s,expected),label);
        app.Post(Cancel);
    }

    static int[] ObservedPaddingContext(IntPtr desktop,Candidate app,string report,Point neutral,Point point) {
        ClearBoxFixtureSelection(app,report,neutral);
        app.Mouse(RightDown,point,2); app.Mouse(RightUp,point);
        var popup=Wait(()=>Unique(desktop,app.Pid,"#32768"),h=>h!=IntPtr.Zero&&IsWindowVisible(h),
            "actual fixture-item popup over exposed lower artwork");
        Check(ReadRows(popup,app.Pid).Count!=0,"Expected the owned item popup.");
        Post(popup,app.Pid,KeyDown,0x1b);
        var after=Observe(report,s=>{
            var last=s.GetProperty("last_action");
            return last.GetProperty("kind").GetString()=="item-menu"&&last.TryGetProperty("state",out var sub)
                &&sub.GetString()=="dismissed";
        },"private right-click target and dismissal");
        return after.GetProperty("last_action").GetProperty("items").EnumerateArray().Select(x=>x.GetInt32()).ToArray();
    }

    static (string Kind,int[] Items,string[] Labels) PinContext(IntPtr desktop,Candidate app,string report,Point p) {
        app.Mouse(RightDown,p,2); app.Mouse(RightUp,p);
        var popup=Wait(()=>Unique(desktop,app.Pid,"#32768"),h=>h!=IntPtr.Zero&&IsWindowVisible(h),"owned pin or item popup");
        var labels=ReadRows(popup,app.Pid).Select(v=>v.label.Replace("&","")).ToArray();
        bool pin=labels.Any(s=>s.Contains("取消固定",StringComparison.Ordinal));
        Post(popup,app.Pid,KeyDown,0x1b);
        Wait(()=>IsWindowVisible(popup),v=>!v,"dismiss verified popup");
        if(pin)return ("cross-box-pin",Array.Empty<int>(),labels);
        var state=Observe(report,s=>{
            var last=s.GetProperty("last_action");
            return last.GetProperty("kind").GetString()=="item-menu"&&last.TryGetProperty("state",out var sub)&&sub.GetString()=="dismissed";
        },"read source target of the loose-item popup");
        return ("item",state.GetProperty("last_action").GetProperty("items").EnumerateArray().Select(v=>v.GetInt32()).ToArray(),labels);
    }

    static object ProbeCrossBoxPin(IntPtr desktop,string name,string exe,string output,Candidate app,string inspect,JsonElement start,string a,string b) {
        JsonElement state=start;
        void Command(string tag,object command) {
            var rev=Revision(state);
            DockAgent(desktop,name,exe,output,app,"pin-"+tag,rev,command);
            state=Observe(inspect,s=>Revision(s)==rev+1,"approve "+tag+" for the scoped pin fixture");
        }
        string owner=StableId(state,a), loose=StableId(state,b);
        Command("owner-box",new {kind="add_box",title="Owner",bounds=new{x=700,y=60,width=260,height=240}});
        long ownerBox=Box(state).GetProperty("id").GetInt64();
        Command("owner",new {kind="place_items",items=new[]{new{item=owner}},home=new{kind="box",box_id=ownerBox}});
        Command("loose",new {kind="place_items",items=new[]{new{item=loose,position=new{x=252,y=144}}},home=new{kind="desktop"}});
        var bBefore=DrawnItem(state,b);
        Command("receiver",new {kind="add_box",title="Receiver",bounds=new{x=300,y=100,width=260,height=240}});
        long receiver=Data(state).GetProperty("boxes").EnumerateArray().Single(v=>v.GetProperty("title").GetString()=="Receiver").GetProperty("id").GetInt64();
        Command("to-dock",new{kind="set_container_form",id=receiver,form="dock"});
        Command("pin",new{kind="pin_items",id=receiver,items=new[]{owner}});
        Command("to-box",new{kind="set_container_form",id=receiver,form="box"});
        var current=BoxGeometry(state,receiver).GetProperty("rect");
        Check(Positive(Bounds(current)),"Converted pin must have a real box.");
        Command("transparent",new {kind="set_box_background",id=receiver,background="transparent"});
        Check(InHome(state,a,ownerBox)&&Home(ModelItem(state,b))=="desktop","The pin must not transfer ownership.");
        var lower=DrawnItem(state,b);
        Check(Same(lower.GetProperty("cell"),bBefore.GetProperty("cell"))&&Same(lower.GetProperty("icon"),bBefore.GetProperty("icon")),
            "The reference box changed B's coordinates.");
        var panel=BoxGeometry(state,receiver);
        var tile=panel.GetProperty("decorations").EnumerateArray().Single(v=>v.GetProperty("key").GetProperty("item").GetString()==owner);
        var imageA=Bounds(tile.GetProperty("icon")); var padA=Bounds(tile.GetProperty("cell"));
        var imageB=Bounds(lower.GetProperty("icon")); var body=Bounds(panel.GetProperty("body"));
        var scan=Enumerable.Range(imageB.L+4,imageB.R-imageB.L-8).Select(x=>new Point(x,Middle(imageB).Y));
        var candidates=scan.Where(p=>Contains(body,p)&&Contains(padA,p)&&!Contains(imageA,p)).ToArray();
        Check(candidates.Length>2,"The converted pin fixture failed to cover genuine B pixels with only padding.");
        var pad=candidates[candidates.Length/2];
        Check(GetClientRect(app.Window,out var client),"Cannot inspect client dimensions.");
        var neutral=new Point(client.R-25,client.T+25);
        int id=RenderId(lower);
        var control=scan.First(p=>!Contains(padA,p)&&!Contains(body,p));
        HitAt(app,inspect,neutral,control,id,"uncovered lower B opens its own hit");
        ClearBoxFixtureSelection(app,inspect,neutral);
        var upper=PinContext(desktop,app,inspect,Middle(imageA));
        Check(upper.Kind=="cross-box-pin","The real pin artwork is not routed to its own pin context.");
        ClearBoxFixtureSelection(app,inspect,neutral);
        app.Mouse(LeftDown,pad,1);
        var left=Observe(inspect,s=>s.GetProperty("captured").GetBoolean(),"left press on real lower artwork registers");
        var leftIds=left.GetProperty("selected").EnumerateArray().Select(v=>v.GetInt32()).ToArray();
        app.Post(Cancel); // Do not launch the default file handler.
        ClearBoxFixtureSelection(app,inspect,neutral);
        var dragged=PinContext(desktop,app,inspect,pad);
        bool correct=leftIds.SequenceEqual(new[]{id})&&dragged.Kind=="item"&&dragged.Items.SequenceEqual(new[]{id});
        Write(Path.Combine(output,"pin-final-inspect.json"),OSState(inspect));
        Write(Path.Combine(output,"pin-geometry.json"),new{pin_icon=imageA.Array(),pin_cell=padA.Array(),lower_icon=imageB.Array(),
            exposed_pad=new[]{pad.X,pad.Y},uncovered_lower=new[]{control.X,control.Y},source_a=a,source_b=b,expected_id=id});
        object hovers=null;
        if(state.TryGetProperty("box_hover",out _)) {
            app.Mouse(Move,pad);
            var lowerHover=Observe(inspect,s=>s.GetProperty("hover").ValueKind==JsonValueKind.Number
                    &&s.GetProperty("hover").GetInt32()==id&&s.GetProperty("box_hover").ValueKind==JsonValueKind.Null,
                "only loose B highlights on its visible pixels under pin padding");
            app.Mouse(Move,Middle(imageA));
            var pinHover=Observe(inspect,s=>{
                var hovered=s.GetProperty("box_hover");
                return s.GetProperty("hover").ValueKind==JsonValueKind.Null&&hovered.ValueKind==JsonValueKind.Object
                    &&hovered.GetProperty("id").GetInt64()==receiver
                    &&hovered.GetProperty("key").GetProperty("item").GetString()==owner;
            },"only the pin highlights on its own visible pixels");
            hovers=new {loose=lowerHover.GetProperty("hover"),pin=pinHover.GetProperty("box_hover")};
            Write(Path.Combine(output,"pin-hover.json"),hovers);
        }
        return new {private_desktop=true,executable=exe,pid=app.Pid,scenario="pin from a different owner survives Dock to Box",
            source_a_preserved=true,expected=id,left=leftIds,right_kind=dragged.Kind,right_items=dragged.Items,
            right_rows=dragged.Labels,real_pin_rows=upper.Labels,padding_route_correct=correct,
            hovers,open_dispatches=OpenCalls(OSState(inspect))};
    }

    public static string RunOrganizerBoxLayers(string exe,string fixture,string a,string b,string output,bool pinOnly) {
        object result=null;
        Exception failure=null;
        var driver=new Thread(()=>{
            IntPtr previous=GetThreadDesktop(GetCurrentThreadId()),input=IntPtr.Zero,desktop=IntPtr.Zero;
            string name="DesktopDrawing.BoxLayers."+Guid.NewGuid().ToString("N");
            try {
                input=OpenInputDesktop(0,false,1);
                var active=DesktopName(input);
                // No switch access: this never becomes the user input desktop.
                desktop=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x00cf,IntPtr.Zero);
                Check(desktop!=IntPtr.Zero&&DesktopName(desktop)==name&&name!=active&&SetThreadDesktop(desktop),"Cannot enter an isolated Win32 input target.");
                SetThreadDpiAwarenessContext(new IntPtr(-4));
                string inspect=Path.Combine(output,"inspect.json"),layout=Path.Combine(output,"layout.json");
                var sourcePaths=new[]{a,b};
                var sourceBytes=sourcePaths.Select(File.ReadAllBytes).ToArray();
                var sourceMeta=sourcePaths.Select(FileState).Select(v=>JsonSerializer.Serialize(v)).ToArray();
                JsonElement final;
                int[] overlap,exposedBelow,oldPlus;
                int[] padding,contextTargets;
                int paddingLeft, expectedPadding;
                uint first,second;
                using(var app=new Candidate(desktop,name,exe,output,output,"first","--preview","--fixture",fixture,"--inspect",inspect,"--layout-state",layout)) {
                    app.FindWindow(); first=app.Pid;
                    var start=Observe(inspect,s=>s.GetProperty("items").GetArrayLength()==2,"initial two-file fixture");
                    Check(Data(start).GetProperty("boxes").GetArrayLength()==0&&Content(start),"The fixture must start without any box.");
                    if(pinOnly) {
                        result=ProbeCrossBoxPin(desktop,name,exe,output,app,inspect,start,a,b);
                        Check(sourcePaths.Select(File.ReadAllBytes).Zip(sourceBytes,(a0,b0)=>a0.SequenceEqual(b0)).All(v=>v),
                            "The pin fixture source file changed.");
                        app.Post(Close); app.ExpectExit();
                        return;
                    }
                    Check(GetClientRect(app.Window,out var client),"Cannot read candidate client.");
                    double dpi=start.GetProperty("dpi").GetDouble()/96.0;
                    int Px(double dip)=>checked((int)Math.Round(dip*dpi,MidpointRounding.AwayFromZero));
                    var oldHot=new Point(client.R-Px(26),client.T+Px(26)); oldPlus=new[]{oldHot.X,oldHot.Y};
                    Check(start.GetProperty("organizer_ui").GetProperty("create").ValueKind==JsonValueKind.Null&&BlankAt(start,oldHot),
                        "The former + position is still advertised as furniture.");
                    app.Image(output,"no-box-before");
                    SendPair(app,oldHot,oldHot);
                    var gone=Observe(inspect,s=>!Content(s),"old + center is genuine blank and hides the preview");
                    Check(Same(Data(gone),Data(start)),"Old + blank press unexpectedly created a box.");
                    SeparatePairs();
                    SendPair(app,oldHot,oldHot);
                    Observe(inspect,Content,"old + center also restores the preview");
                    SeparatePairs();

                    var created=app.Shortcut(0x42,()=>Observe(inspect,s=>Data(s).GetProperty("boxes").GetArrayLength()==1,
                        "Ctrl+Shift+B creates from zero boxes"),shift:true);
                    var body=Bounds(BoxUI(created).GetProperty("body"));
                    app.Drag(Center(DrawnItem(created,a)),Middle(body));
                    var boxed=Observe(inspect,s=>Home(ModelItem(s,a))=="box","mouse moves A into its box");
                    long id=Box(boxed).GetProperty("id").GetInt64();
                    string stableB=StableId(boxed,b);
                    Check(Home(ModelItem(boxed,b))=="desktop","B must remain loose.");
                    DockAgent(desktop,name,exe,output,app,"stage-loose-b",Revision(boxed),
                        new {kind="place_items",items=new[]{new {item=stableB,position=new {x=230,y=215}}},home=new {kind="desktop"}});
                    var positioned=Observe(inspect,s=>Revision(s)==Revision(boxed)+1,"isolated B anchor");
                    var lowerBefore=DrawnItem(positioned,b);
                    var upper=Center(DrawnItem(positioned,a));
                    var lower=Center(lowerBefore);
                    var oldRect=Bounds(BoxUI(positioned).GetProperty("rect"));
                    var oldBounds=Box(positioned).GetProperty("bounds");
                    int Dip(int px)=>checked((int)Math.Round(px/dpi,MidpointRounding.AwayFromZero));
                    // A's upper group lands just left of B. Both icons overlap;
                    // B also has an exposed right side inside the panel interior.
                    int x=Dip(oldRect.L+lower.X-upper.X-Px(38)),y=Dip(oldRect.T+lower.Y-upper.Y);
                    DockAgent(desktop,name,exe,output,app,"overlap-panel",Revision(positioned),
                        new {kind="set_box_bounds",id,bounds=new {x,y,width=oldBounds.GetProperty("width").GetInt32(),
                            height=oldBounds.GetProperty("height").GetInt32()}});
                    var overlapping=Observe(inspect,s=>Revision(s)==Revision(positioned)+1,"box projected over stationary B");
                    var ta=DrawnItem(overlapping,a); var tb=DrawnItem(overlapping,b);
                    Check(Same(lowerBefore.GetProperty("cell"),tb.GetProperty("cell"))&&Same(lowerBefore.GetProperty("icon"),tb.GetProperty("icon")),
                        "Moving the box changed the underlying B location.");
                    body=Bounds(BoxUI(overlapping).GetProperty("body"));
                    var aIcon=Bounds(ta.GetProperty("icon"));var bIcon=Bounds(tb.GetProperty("icon"));
                    var both=Overlap(Overlap(aIcon,bIcon),body);
                    Check(Positive(both),"The fixture does not overlap both physical icon rectangles.");
                    var shared=Middle(both); overlap=new[]{shared.X,shared.Y};
                    var hitA=Bounds(ta.GetProperty("hit_icon"));
                    var hitB=Bounds(tb.GetProperty("hit_icon"));
                    var clearCandidates=Enumerable.Range(bIcon.L,bIcon.R-bIcon.L)
                        .Select(v=>new Point(v,lower.Y)).Where(p=>Contains(body,p)&&Contains(hitB,p)&&!Contains(hitA,p)).ToArray();
                    Check(clearCandidates.Length>1,"The box-member overlap left no visible part of B available as a differential hit.");
                    var exposed=clearCandidates[clearCandidates.Length/2];exposedBelow=new[]{exposed.X,exposed.Y};
                    var padCandidates=Enumerable.Range(bIcon.L+2,bIcon.R-bIcon.L-4).Select(v=>new Point(v,lower.Y))
                        .Where(p=>Contains(body,p)&&!Contains(aIcon,p)&&Contains(hitB,p))
                        .Where(p=>p.X>=aIcon.R+Px(6)&&p.X<aIcon.R+Px(18)).ToArray();
                    Check(padCandidates.Length>1,"Fixture no longer shows a differential lower pixel in the upper cell padding.");
                    var pad=padCandidates[padCandidates.Length/2];padding=new[]{pad.X,pad.Y};
                    expectedPadding=RenderId(tb);
                    var panelBlank=BareInterior(body,hitA,hitB,Bounds(ta.GetProperty("hit_label")),Bounds(tb.GetProperty("hit_label")),
                        Bounds(BoxUI(overlapping).GetProperty("resize")));

                    var transparent=SetBoxMenuBackground(desktop,app,inspect,overlapping,"transparent","透明",output);
                    app.Image(output,"transparent-overlap");
                    HitAt(app,inspect,oldHot,shared,RenderId(ta),"boxed A wins the shared icon pixels");
                    HitAt(app,inspect,oldHot,exposed,RenderId(tb),"the exposed lower B remains directly clickable");
                    ClearBoxFixtureSelection(app,inspect,oldHot);
                    app.Mouse(LeftDown,pad,1);
                    var paddingHit=Observe(inspect,s=>s.GetProperty("selected").GetArrayLength()==1,"left target under upper padding");
                    paddingLeft=paddingHit.GetProperty("selected")[0].GetInt32();
                    app.Post(Cancel);
                    contextTargets=ObservedPaddingContext(desktop,app,inspect,oldHot,pad);
                    Write(Path.Combine(output,"padding-targets.json"),new{
                        source_a=a,source_b=b,shared_point=overlap,upper_icon=aIcon.Array(),lower_icon=bIcon.Array(),upper_icon_nominal_cell=hitA.Array(),
                        pad=padding,expected=expectedPadding,left=paddingLeft,right=contextTargets,old_hit_top=Contains(hitA,pad),
                    });
                    ClearBoxFixtureSelection(app,inspect,oldHot);
                    SeparatePairs();
                    SendPair(app,panelBlank,panelBlank);
                    var boxBlank=AssertNoToggle(inspect,transparent,output,"transparent-body-is-not-wallpaper");
                    Check(boxBlank.GetProperty("selected").GetArrayLength()==0,"A visual hole in an otherwise empty box hit an item.");

                    var translucent=SetBoxMenuBackground(desktop,app,inspect,transparent,"translucent","半透明",output);
                    app.Image(output,"translucent-overlap");
                    ClearBoxFixtureSelection(app,inspect,oldHot);
                    SeparatePairs();
                    SendPair(app,exposed,exposed);
                    var tinted=AssertNoToggle(inspect,translucent,output,"translucent-body-blocks-lower-hit");
                    Check(tinted.GetProperty("selected").GetArrayLength()==0,"A translucent panel let a click reach the lower item.");
                    var opaque=SetBoxMenuBackground(desktop,app,inspect,translucent,"opaque","不透明",output);
                    app.Image(output,"opaque-overlap");
                    ClearBoxFixtureSelection(app,inspect,oldHot);
                    SeparatePairs();
                    SendPair(app,exposed,exposed);
                    var blocked=AssertNoToggle(inspect,opaque,output,"opaque-body-blocks-lower-hit");
                    Check(blocked.GetProperty("selected").GetArrayLength()==0,"An opaque panel let a click reach the lower item.");
                    final=SetBoxMenuBackground(desktop,app,inspect,opaque,"transparent","透明",output);
                    Check(Same(DrawnItem(final,b).GetProperty("icon"),lowerBefore.GetProperty("icon")),
                        "Changing background mode shifted B.");
                    Write(Path.Combine(output,"before-restart.json"),final);
                    File.Copy(layout,Path.Combine(output,"saved-layout.json"));
                    app.Post(Close); app.ExpectExit();
                }
                var fresh=Path.Combine(output,"inspect-cold.json");
                using(var app=new Candidate(desktop,name,exe,output,output,"cold","--preview","--fixture",fixture,"--inspect",fresh,"--layout-state",layout)) {
                    app.FindWindow();second=app.Pid;Check(first!=second,"Did not start a new candidate process.");
                    var returned=Observe(fresh,s=>Data(s).GetProperty("boxes").GetArrayLength()==1,"cold start loaded the existing layout");
                    Check(BoxBackground(returned)=="transparent"&&Same(Data(returned),Data(final))&&Same(BoxUI(returned),BoxUI(final)),
                        "Cold restart changed the saved background, box, membership or geometry.");
                    foreach(string path in sourcePaths) {
                        Check(Same(DrawnItem(returned,path).GetProperty("icon"),DrawnItem(final,path).GetProperty("icon")),
                            "Restart shifted a source projection.");
                    }
                    CheckAgentSnapshot(desktop,name,exe,output,app,"cold",returned);
                    app.Image(output,"cold-transparent");
                    var neutral=new Point(oldPlus[0],oldPlus[1]);
                    HitAt(app,fresh,neutral,new Point(overlap[0],overlap[1]),RenderId(DrawnItem(returned,a)),"cold overlap still hits A");
                    HitAt(app,fresh,neutral,new Point(exposedBelow[0],exposedBelow[1]),RenderId(DrawnItem(returned,b)),"cold transparent region hits B");
                    Write(Path.Combine(output,"cold-input.json"),OSState(fresh));
                    app.Post(Close); app.ExpectExit();
                }
                Check(sourcePaths.Select(File.ReadAllBytes).Zip(sourceBytes,(a0,b0)=>a0.SequenceEqual(b0)).All(v=>v)
                    &&sourcePaths.Select(FileState).Select(v=>JsonSerializer.Serialize(v)).SequenceEqual(sourceMeta),
                    "The disposable desktop sources changed on disk.");
                result=new {private_desktop=true,executable=exe,processes=new{first,second},saved_background="transparent",
                    old_plus=oldPlus,old_plus_is_genuine_blank=true,overlap,exposed_lower_hit=exposedBelow,
                    padding,expected_padding_target=expectedPadding,left_padding_target=paddingLeft,right_padding_targets=contextTargets,
                    padding_route_correct=paddingLeft==expectedPadding&&contextTargets.SequenceEqual(new[]{expectedPadding}),
                    box_before_and_after_equal=true,source_files_unchanged=true};
            } catch(Exception error) {failure=error;}
            finally{
                SetThreadDesktop(previous);
                if(desktop!=IntPtr.Zero)CloseDesktop(desktop);
                if(input!=IntPtr.Zero)CloseDesktop(input);
            }
        });
        driver.Start(); driver.Join();
        if(failure!=null)throw new InvalidOperationException("Box Layer Release acceptance failed.",failure);
        return JsonSerializer.Serialize(result,EvidenceJson);
    }
}
}
