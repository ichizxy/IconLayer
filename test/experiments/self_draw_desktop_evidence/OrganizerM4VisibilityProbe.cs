// Uses only HWND messages on an unswitched Win32 desktop and the official IPC.
using System;
using System.IO;
using System.Linq;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Threading;

namespace DesktopDrawingEvidence {
public static partial class FixtureProbe {
    [DllImport("user32.dll")] static extern uint GetDoubleClickTime();
    static bool Content(JsonElement state)=>state.GetProperty("content_visible").GetBoolean();
    static uint OpenCalls(JsonElement state)=>state.GetProperty("open_dispatches").GetUInt32();
    static bool At(JsonElement r,Point p)=>r.ValueKind==JsonValueKind.Array&&Contains(Bounds(r),p);
    static bool BlankAt(JsonElement state,Point p) {
        var ui=state.GetProperty("organizer_ui");
        return !At(ui.GetProperty("create"),p) && (!ui.TryGetProperty("overflow_control",out var overflow)||!At(overflow,p))
            && !ui.GetProperty("boxes").EnumerateArray().Any(row=>At(row.GetProperty("rect"),p))
            && !ui.GetProperty("docks").EnumerateArray().Any(row=>At(row.GetProperty("rect"),p)||At(row.GetProperty("trigger"),p))
            && !state.GetProperty("items").EnumerateArray().Any(row=>At(row.GetProperty("hit_icon"),p)||At(row.GetProperty("hit_label"),p));
    }

    static Point[] CrossItemEdge(JsonElement s,string path,Rect area) {
        var hit=Bounds(DrawnItem(s,path).GetProperty("hit_icon"));
        int x=(hit.L+hit.R)/2, y=(hit.T+hit.B)/2;
        foreach(var pair in new[]{
            new[]{new Point(hit.R-1,y),new Point(hit.R,y)},new[]{new Point(hit.L,y),new Point(hit.L-1,y)},
            new[]{new Point(x,hit.T),new Point(x,hit.T-1)},new[]{new Point(x,hit.B-1),new Point(x,hit.B)}}) {
            if(Contains(area,pair[1])&&BlankAt(s,pair[1]))return pair;
        }
        throw new InvalidOperationException("The blocked fixture has no adjacent (one-pixel) genuine background point.");
    }

    static void SeparatePairs()=>Thread.Sleep(checked((int)GetDoubleClickTime()+55));
    static void PairPause()=>Thread.Sleep((int)Math.Clamp(GetDoubleClickTime()/8,15u,60u));
    static void SendPair(Candidate app,Point first,Point second) {
        app.Click(first); PairPause(); app.Click(second);
    }

    static JsonElement VisibilityAgent(IntPtr desktop,string name,string exe,string output,Candidate app,string label,object request) {
        string file="agent-"+label;
        using(var cli=new Candidate(desktop,name,exe,output,output,file,"--organizer",JsonSerializer.Serialize(request),"--preview-pid",app.Pid.ToString()))cli.ExpectExit();
        var data=OSState(Path.Combine(output,file+"-stdout.txt"));
        Check(data.ValueKind==JsonValueKind.Object&&data.GetProperty("ok").GetBoolean(),"No agent response: "+label);
        Check(data.GetProperty("visibility_layers").GetInt32()==1&&data.GetProperty("commit").ValueKind==JsonValueKind.Null,"Visibility wrote a data commit or targeted other windows.");
        return data;
    }

    static void SameVisibleProjection(JsonElement a,JsonElement b) {
        Check(Same(a.GetProperty("organizer_ui"),b.GetProperty("organizer_ui")),"Restored box/Dock geometry or prior collapse changed.");
        var before=a.GetProperty("items").EnumerateArray().ToArray();
        var after=b.GetProperty("items").EnumerateArray().ToArray();
        Check(before.Length==after.Length&&before.Zip(after,(l,r)=>
            Same(l.GetProperty("organizer_id"),r.GetProperty("organizer_id"))&&Same(l.GetProperty("icon"),r.GetProperty("icon"))
            &&Same(l.GetProperty("hit_icon"),r.GetProperty("hit_icon"))).All(v=>v),"Restored desktop icons or hits changed.");
    }

    static void HiddenProjection(JsonElement data,JsonElement baseline) {
        var ui=data.GetProperty("organizer_ui");
        Check(!Content(data)&&data.GetProperty("visibility_layers").GetInt32()==1,"Content did not become hidden in this window.");
        Check(data.GetProperty("items").GetArrayLength()==0&&ui.GetProperty("boxes").GetArrayLength()==0
            &&ui.GetProperty("docks").GetArrayLength()==0&&ui.GetProperty("create").ValueKind==JsonValueKind.Null,
            "Hidden content still advertises visible items, a box, Dock or a clickable create button.");
        Check(Same(Data(data),Data(baseline)),"A visibility operation changed the layout Snapshot or revision.");
    }

    static JsonElement DockAtRest(Candidate app,string report,Point blank,long id,long revision) {
        app.Mouse(Move,blank);
        return Observe(report,s=>Content(s)&&Revision(s)==revision
            &&DockGeometry(s,id).GetProperty("reveal_progress").GetDouble()==0
            &&!s.GetProperty("organizer_ui").GetProperty("animation_timer_active").GetBoolean(),"Dock collapsed again while content is visible");
    }

    static JsonElement AssertNoToggle(string report,JsonElement baseline,string output,string label,bool visible=true,uint? open=null) {
        // Each pair was queued to this window. Let its double-click window
        // elapse before beginning an independent gesture.
        SeparatePairs();
        var data=OSState(report);
        Check(data.ValueKind==JsonValueKind.Object&&Content(data)==visible,"Visibility changed after "+label);
        Check(Same(Data(data),Data(baseline)),"Layout changed after "+label);
        Check(OpenCalls(data)==(open??OpenCalls(baseline)),"Unexpected open dispatch after "+label);
        Write(Path.Combine(output,label+".json"),data);
        return data;
    }

    public static string RunOrganizerM4Visibility(string exe,string fixture,string output,long oldBox,long otherBox,int[] empty) {
        object result=null; Exception failure=null;
        var thread=new Thread(()=>{
            IntPtr old=GetThreadDesktop(GetCurrentThreadId()),input=IntPtr.Zero,desktop=IntPtr.Zero;
            string name="DesktopDrawing.M4Visibility."+Guid.NewGuid().ToString("N");
            try {
                input=OpenInputDesktop(0,false,1);
                var originalInput=DesktopName(input);
                desktop=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x00cf,IntPtr.Zero);
                Check(desktop!=IntPtr.Zero&&DesktopName(desktop)==name&&name!=originalInput&&SetThreadDesktop(desktop),"Could not verify an inactive private desktop.");
                SetThreadDpiAwarenessContext(new IntPtr(-4));
                string layout=Path.Combine(output,"layout.json"),report=Path.Combine(output,"inspect.json");
                string a=Path.Combine(fixture,"A-owner.txt"),b=Path.Combine(fixture,"B-other-box.txt"),c=Path.Combine(fixture,"C-loose.txt");
                // The restricted preview can't activate BMP files, regardless
                // of the active user's file association. A real Shell canary
                // is exercised separately through the isolated LiveHost.
                string blocked=Path.Combine(fixture,"sample-artwork.bmp");
                var originalFiles=Directory.GetFiles(fixture).OrderBy(p=>p).ToArray();
                var originalBytes=originalFiles.Select(File.ReadAllBytes).ToArray();
                var originalMeta=originalFiles.Select(FileState).Select(meta=>JsonSerializer.Serialize(meta)).ToArray();
                var blank=new Point(empty[0],empty[1]);
                uint pid;
                using(var app=new Candidate(desktop,name,exe,output,output,"m4","--preview","--fixture",fixture,"--inspect",report,"--layout-state",layout)) {
                    app.FindWindow(); pid=app.Pid;
                    Check(GetClientRect(app.Window,out var area)&&Contains(area,blank),"The saved empty point is outside this preview.");
                    var start=Observe(report,s=>Content(s)&&HasItem(s,blocked),"reopen the exact M3 fixture in the final Release");
                    Check(InHome(start,a,oldBox)&&InHome(start,b,otherBox)&&Home(ModelItem(start,c))=="desktop","The M3 homes did not survive into the final Release.");
                    var savedBox=BoxGeometry(start,oldBox).GetProperty("rect");
                    var savedX=BoxGeometry(start,otherBox).GetProperty("rect");
                    string blockedId=StableId(start,blocked);

                    // The affected M3 path: four actual tiles plus one divider
                    // should still fit into the original four-slot rectangle.
                    app.Click(Middle(Bounds(BoxGeometry(start,oldBox).GetProperty("menu"))));
                    ChooseDockMenu(desktop,app,"转为 Dock");
                    var launcher=Observe(report,s=>IsForm(s,oldBox,"dock"),"final Release enters Dock via box menu");
                    DockAgent(desktop,name,exe,output,app,"pin-fourth-item",Revision(launcher),
                        new {kind="pin_items",id=oldBox,items=new[]{blockedId}});
                    var four=Observe(report,s=>Container(s,oldBox).GetProperty("tiles").GetArrayLength()==5,"four launch items plus divider");
                    app.Click(Middle(Bounds(DockGeometry(four,oldBox).GetProperty("menu"))));
                    ChooseDockMenu(desktop,app,"转为盒子");
                    var returned=Observe(report,s=>IsForm(s,oldBox,"box"),"final Release returns to original box");
                    var compact=BoxGeometry(returned,oldBox);
                    Check(Same(savedBox,compact.GetProperty("rect"))&&Same(savedX,BoxGeometry(returned,otherBox).GetProperty("rect")),"Returning the Dock displaced its box or X.");
                    Check(compact.GetProperty("item_count").GetInt32()==4&&compact.GetProperty("page_capacity").GetInt32()==4
                        &&compact.GetProperty("last_page").GetInt32()==0,"A divider consumed an item place or caused a needless second page.");
                    var divider=compact.GetProperty("decorations").EnumerateArray().Single(row=>row.GetProperty("key").GetProperty("kind").GetString()=="separator");
                    var line=Bounds(divider.GetProperty("cell"));
                    var spacing=returned.GetProperty("grid").GetProperty("spacing");
                    var tileSize=Math.Min(spacing[0].GetInt32(),spacing[1].GetInt32());
                    Check(Math.Min(line.R-line.L,line.B-line.T)<tileSize/4,"The box divider still occupies a tile-sized hit cell.");
                    var leftIcon=Bounds(DrawnItem(returned,a).GetProperty("icon"));
                    var cKey=StableId(returned,c);
                    var cRef=compact.GetProperty("decorations").EnumerateArray().Single(row=>
                        row.GetProperty("key").TryGetProperty("item",out var key)&&key.GetString()==cKey);
                    var rightIcon=Bounds(cRef.GetProperty("icon"));
                    Check(leftIcon.R<=line.L&&line.R<=rightIcon.L&&Middle(leftIcon).Y==Middle(rightIcon).Y,
                        "The divider was not placed in the same-row gap between its original adjacent items.");
                    Write(Path.Combine(output,"01-four-items-divider-one-page.json"),returned);

                    long dockId;
                    var add=DockAgent(desktop,name,exe,output,app,"add-auto-hide-dock",Revision(returned),
                        new {kind="add_dock",title="显隐测试",bounds=new{x=100,y=100,width=270,height=220},settings=new{edge="bottom",auto_hide=true}});
                    dockId=add.GetProperty("snapshot").GetProperty("boxes").EnumerateArray().Single(v=>v.GetProperty("title").GetString()=="显隐测试").GetProperty("id").GetInt64();
                    DockAgent(desktop,name,exe,output,app,"pin-dock-fixtures",Revision(returned)+1,
                        new {kind="pin_items",id=dockId,items=new[]{StableId(returned,b),StableId(returned,c)}});
                    DockAgent(desktop,name,exe,output,app,"add-dock-divider",Revision(returned)+2,new {kind="add_separator",id=dockId});
                    var fixedRail=DockAgent(desktop,name,exe,output,app,"add-visible-dock",Revision(returned)+3,
                        new {kind="add_dock",title="常显测试",bounds=new{x=105,y=105,width=270,height=220},settings=new{edge="right",auto_hide=false}});
                    var fixedId=fixedRail.GetProperty("snapshot").GetProperty("boxes").EnumerateArray().Single(v=>v.GetProperty("title").GetString()=="常显测试").GetProperty("id").GetInt64();
                    DockAgent(desktop,name,exe,output,app,"pin-visible-dock-fixture",Revision(returned)+4,
                        new {kind="pin_items",id=fixedId,items=new[]{StableId(returned,a)}});
                    var baseline=DockAtRest(app,report,blank, dockId,Revision(returned)+5);
                    Check(DockGeometry(baseline,fixedId).GetProperty("expanded").GetBoolean(),"The second Dock must already be visible before the visibility test.");
                    Check(BlankAt(baseline,blank),"The saved M3 anchor is no longer genuine background.");
                    var savedBytes=File.ReadAllBytes(layout);
                    Write(Path.Combine(output,"02-baseline-box-loose-and-both-docks.json"),baseline);

                    SeparatePairs();
                    SendPair(app,blank,blank);
                    var hidden=Observe(report,s=>!Content(s),"two genuine blank clicks hide the arranged desktop");
                    HiddenProjection(hidden,baseline);
                    var hiddenAnswer=VisibilityAgent(desktop,name,exe,output,app,"snapshot-hidden",new{version=1,op="snapshot"});
                    Check(!Content(hiddenAnswer)&&Same(hiddenAnswer.GetProperty("snapshot"),Data(baseline))
                        &&Same(hiddenAnswer.GetProperty("ui"),hidden.GetProperty("organizer_ui")),"Agent did not report the exact hidden HWND presentation.");
                    Write(Path.Combine(output,"03-hidden-by-mouse.json"),hidden);

                    SeparatePairs();
                    SendPair(app,blank,blank);
                    Observe(report,Content,"two genuine blank clicks show the arranged desktop again");
                    var shown=DockAtRest(app,report,blank,dockId,Revision(baseline));
                    SameVisibleProjection(baseline,shown);
                    Check(Same(Data(shown),Data(baseline)),"Mouse hide/show changed the logical layout.");
                    Write(Path.Combine(output,"04-shown-by-mouse.json"),shown);

                    var body=Bounds(BoxGeometry(shown,otherBox).GetProperty("body"));
                    var emptyBox=new Point(body.R-42,body.B-45);
                    Check(Contains(body,emptyBox)&&!shown.GetProperty("items").EnumerateArray().Any(v=>At(v.GetProperty("hit_icon"),emptyBox)||At(v.GetProperty("hit_label"),emptyBox)),
                        "The chosen empty point inside X did not avoid visible projects.");
                    SeparatePairs(); SendPair(app,emptyBox,emptyBox);
                    AssertNoToggle(report,baseline,output,"05-box-interior-is-not-background");
                    var onBoxDivider=Middle(line);
                    SendPair(app,onBoxDivider,onBoxDivider);
                    AssertNoToggle(report,baseline,output,"05b-box-divider-does-not-hide");

                    var trigger=Middle(Bounds(DockGeometry(shown,dockId).GetProperty("trigger")));
                    SendPair(app,trigger,trigger);
                    AssertNoToggle(report,baseline,output,"06-dock-trigger-does-not-hide");
                    app.Mouse(Move,trigger);
                    var raised=Observe(report,s=>Content(s)&&DockGeometry(s,dockId).GetProperty("reveal_progress").GetDouble()==1,"private Dock expands at its real edge trigger");
                    var dividerTile=DockGeometry(raised,dockId).GetProperty("tiles").EnumerateArray().Single(tile=>tile.GetProperty("key").GetProperty("kind").GetString()=="separator");
                    var onSeparator=Middle(Bounds(dividerTile.GetProperty("hit")));
                    SendPair(app,onSeparator,onSeparator);
                    AssertNoToggle(report,baseline,output,"07-dock-divider-does-not-hide");
                    var reset=DockAtRest(app,report,blank,dockId,Revision(baseline));

                    // Both directions cross an actual item boundary by just
                    // one pixel, not enough for pointer distance to explain
                    // why the two-click sequence failed to toggle visibility.
                    var across=CrossItemEdge(reset,blocked,area);
                    SendPair(app,across[0],across[1]);
                    AssertNoToggle(report,baseline,output,"08-item-then-adjacent-blank");
                    SendPair(app,across[1],across[0]);
                    AssertNoToggle(report,baseline,output,"09-blank-then-adjacent-item");

                    var beyond=new Point(blank.X+112,blank.Y-105);
                    Check(Contains(area,beyond)&&BlankAt(reset,beyond),"No clear path for the marquee replay.");
                    app.Mouse(LeftDown,blank,1);app.Mouse(Move,beyond,1);
                    Observe(report,s=>Content(s)&&s.GetProperty("marquee").ValueKind==JsonValueKind.Array,"real marquee entered active tracking");
                    app.Mouse(Move,blank,1);app.Mouse(LeftUp,blank);
                    PairPause();app.Click(blank);
                    AssertNoToggle(report,baseline,output,"10-marquee-ending-at-start-with-following-click");

                    var blockedCenter=Center(DrawnItem(reset,blocked));
                    app.Click(blockedCenter); PairPause(); app.Click(blockedCenter);
                    var exactlyOne=AssertNoToggle(report,baseline,output,"11-icon-double-click-once",open:OpenCalls(baseline)+1);
                    Check(exactlyOne.GetProperty("last_action").GetProperty("kind").GetString()=="error","The deliberately restricted BMP open should not reach a user file handler.");
                    Check(Only(exactlyOne,RenderId(DrawnItem(exactlyOne,blocked))),"Double click did not target only the self-generated BMP.");

                    var turnOff=VisibilityAgent(desktop,name,exe,output,app,"hide",new {version=1,op="set_visibility",visible=false});
                    Check(!Content(turnOff)&&Same(turnOff.GetProperty("snapshot"),Data(baseline)),"Agent hide unexpectedly changed the model.");
                    var agentHidden=Observe(report,s=>!Content(s),"Agent hides the same real window");
                    HiddenProjection(agentHidden,baseline);
                    Check(Same(agentHidden.GetProperty("selected"),exactlyOne.GetProperty("selected")),"Agent hide lost the logical selection.");
                    Check(SendMessageTimeout(app.Window,KeyDown,new IntPtr(0x0d),new IntPtr(1),2,1000,out _)!=IntPtr.Zero,"Could not deliver Enter to the isolated hidden window.");
                    AssertNoToggle(report,baseline,output,"12-hidden-enter-does-not-activate",visible:false,open:OpenCalls(baseline)+1);

                    app.Mouse(RightDown,blank,2);app.Mouse(RightUp,blank);
                    var popup=Wait(()=>Unique(desktop,pid,"#32768"),h=>h!=IntPtr.Zero&&IsWindowVisible(h),"owned restricted background menu remains available");
                    Post(popup,pid,KeyDown,0x1b);
                    Observe(report,s=>s.GetProperty("last_action").GetProperty("kind").GetString()=="desktop-background-menu"&&DismissedArt(s),"private background menu dismissed without invoking any command");
                    AssertNoToggle(report,baseline,output,"13-hidden-right-click-owned-fixture-menu",visible:false,open:OpenCalls(baseline)+1);

                    var turnOn=VisibilityAgent(desktop,name,exe,output,app,"show",new {version=1,op="set_visibility",visible=true});
                    Check(Content(turnOn)&&Same(turnOn.GetProperty("snapshot"),Data(baseline)),"Agent show unexpectedly changed the model.");
                    var last=DockAtRest(app,report,blank,dockId,Revision(baseline));
                    SameVisibleProjection(baseline,last);
                    Check(Same(Data(last),Data(baseline))&&savedBytes.SequenceEqual(File.ReadAllBytes(layout)),"Visibility operations wrote persistent layout data.");
                    Write(Path.Combine(output,"14-restored-layout-not-written.json"),last);
                    app.Post(Close);app.ExpectExit();
                }

                Check(originalFiles.SequenceEqual(Directory.GetFiles(fixture).OrderBy(p=>p))
                    &&originalFiles.Select(FileState).Select(v=>JsonSerializer.Serialize(v)).SequenceEqual(originalMeta)
                    &&originalFiles.Select(File.ReadAllBytes).Zip(originalBytes,(l,r)=>l.SequenceEqual(r)).All(v=>v),"Test changed one of the M3 source files.");
                var current=OpenInputDesktop(0,false,1);
                try {Check(DesktopName(current)==originalInput,"Input desktop changed.");} finally {if(current!=IntPtr.Zero)CloseDesktop(current);}
                result=new {candidate=exe,pid,fixture,blank_client=empty,mouse_blank_hide_show=true,nonblank_and_cross_target_gestures_do_not_hide=true,
                    marquee_then_click_does_not_hide=true,icon_double_click_dispatches_once_but_preview_rejects_BMP=true,hidden_keyboard_does_not_open=true,
                    private_background_popup_retained=true,agent_visibility_and_hidden_geometry_match=true,box_dock_refs_and_collapsed_state_preserved=true,
                    four_items_and_divider_in_one_box_page=true,layout_bytes_and_source_files_unchanged=true,
                    actual_taskbar_or_Explorer_desktop_interaction=false};
            } catch(Exception error) {failure=error;}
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
