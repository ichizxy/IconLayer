[CmdletBinding()]
param(
    [Parameter(Mandatory)][int]$ProcessId,
    [Parameter(Mandatory)][ValidatePattern('^[a-z][a-z0-9-]+\.json$')][string]$StateFile
)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$output = Join-Path $project 'test/output/self-draw-desktop'
$p = Get-Process -Id $ProcessId
if ($p.ProcessName -ne 'self_draw_desktop' -or $p.MainWindowTitle -ne '自绘桌面预览') { throw 'Not the dedicated self-draw preview.' }
$statePath = Join-Path $output $StateFile
if (-not ('DesktopEvidence.CaptureTransfer' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace DesktopEvidence {
public static class CaptureTransfer {
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int left,top,right,bottom; }
    [StructLayout(LayoutKind.Sequential)] struct GuiInfo {
        public uint size,flags;
        public IntPtr active,focus,capture,menu,moveSize,caret;
        public Rect caretRect;
    }
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread,ref GuiInfo info);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint helper,uint preview,bool attach);
    [DllImport("user32.dll")] static extern IntPtr SetCapture(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool ReleaseCapture();
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr dpi);
    [DllImport("user32.dll",EntryPoint="PostMessageW",SetLastError=true)] static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr wp,IntPtr lp);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateWindowEx(uint ex,string cls,string title,uint style,int x,int y,int width,int height,IntPtr parent,IntPtr menu,IntPtr instance,IntPtr param);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr hwnd);
    static uint OwnThread(IntPtr preview,int pid) {
        uint actual; uint thread=GetWindowThreadProcessId(preview,out actual);
        if(thread==0 || pid!=actual) throw new InvalidOperationException("Preview HWND changed owner");
        return thread;
    }
    static IntPtr Capture(uint thread) {
        GuiInfo info=new GuiInfo {size=(uint)Marshal.SizeOf(typeof(GuiInfo))};
        if(!GetGUIThreadInfo(thread,ref info)) throw new InvalidOperationException("Cannot observe the preview input queue");
        return info.capture;
    }
    public static long PreviewOwner(IntPtr preview,int pid) { return Capture(OwnThread(preview,pid)).ToInt64(); }
    public static void Post(IntPtr preview,int pid,uint msg,int wp,int x,int y) {
        OwnThread(preview,pid);
        IntPtr previous=SetThreadDpiAwarenessContext(new IntPtr(-4));
        try { if(!PostMessage(preview,msg,new IntPtr(wp),new IntPtr((x&65535)|(y<<16)))) throw new InvalidOperationException("PostMessage failed"); }
        finally { if(previous!=IntPtr.Zero) SetThreadDpiAwarenessContext(previous); }
    }
    public static long[] TakeAndRelease(IntPtr preview,int pid) {
        uint target=OwnThread(preview,pid), current=GetCurrentThreadId();
        if(Capture(target)!=preview) throw new InvalidOperationException("Preview did not own capture before transfer");
        // Separate, test-owned hidden HWND. No focus transfer to a user's app.
        IntPtr sink=CreateWindowEx(0,"STATIC","Desktop evidence capture sink",0x80000000,-30000,-30000,12,12,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero);
        if(sink==IntPtr.Zero) throw new InvalidOperationException("Could not create a test capture sink");
        bool attached=false;
        try {
            attached=AttachThreadInput(current,target,true);
            if(!attached) throw new InvalidOperationException("Unable to join the two test window input queues");
            var before=Capture(target);
            var prior=SetCapture(sink);
            var actual=Capture(target);
            if(actual!=sink) throw new InvalidOperationException("Capture did not move to the helper HWND");
            if(!ReleaseCapture()) throw new InvalidOperationException("Unable to release helper capture");
            return new[] { before.ToInt64(),prior.ToInt64(),sink.ToInt64(),actual.ToInt64(),Capture(target).ToInt64() };
        } finally {
            if(attached) {
                if(Capture(current)==sink) ReleaseCapture();
                AttachThreadInput(current,target,false);
            }
            DestroyWindow(sink);
        }
    }
}
}
'@
}
function Read-State { Start-Sleep -Milliseconds 180; Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json }
function Post([uint32]$Message,[int]$Value,[int]$X,[int]$Y) {
    [DesktopEvidence.CaptureTransfer]::Post($p.MainWindowHandle,$ProcessId,$Message,$Value,$X,$Y)
}
function Cells($State) { $State.items | Sort-Object id | Select-Object id,cell | ConvertTo-Json -Depth 4 -Compress }
$before=Read-State
if(!$before.active -or $before.captured -or $before.dpi -ne 144) { throw 'Expected the test preview to be active, idle, and on the 144-DPI fixture monitor.' }
$item=$before.items | Where-Object id -eq 6
$sx=[int](($item.icon[0]+$item.icon[2])/2); $sy=[int](($item.icon[1]+$item.icon[3])/2)
$dx=$sx+$before.grid.spacing[0]
Post 0x201 1 $sx $sy
Post 0x200 1 $dx $sy
$drag=Read-State
if(!$drag.captured -or $null -eq $drag.drag -or $drag.drag.placements.Count -ne 1) { throw 'No live drag to cancel.' }
$transfer=[DesktopEvidence.CaptureTransfer]::TakeAndRelease($p.MainWindowHandle,$ProcessId)
$afterTransfer=Read-State
# A late up must not deliver the abandoned placement.
Post 0x202 0 $dx $sy
$afterLateUp=Read-State
$same=(Cells $before) -ceq (Cells $afterLateUp)
$result=[ordered]@{
    scope='Synthetic drag input only to verified preview HWND; genuine SetCapture transfer to a separately test-owned helper HWND.';
    previewWindow=$p.MainWindowHandle.ToInt64(); ownerAfterAttaching=$transfer[0]; ownerReturnedBySetCapture=$transfer[1];
    helperWindow=$transfer[2]; ownerAfterTransfer=$transfer[3]; ownerAfterRelease=$transfer[4];
    activeBefore=$before.active; activeAfterTransfer=$afterTransfer.active; dragPreview=$drag.drag;
    dragAfterTransfer=$afterTransfer.drag; captureReportedAfterTransfer=$afterTransfer.captured;
    dragAfterLateUp=$afterLateUp.drag; actualCaptureAfterLateUp=[DesktopEvidence.CaptureTransfer]::PreviewOwner($p.MainWindowHandle,$ProcessId);
    positionsUnchanged=$same; finalAction=$afterLateUp.last_action;
}
$result['passed']=$transfer[3] -eq $transfer[2] -and $transfer[4] -eq 0 -and $null -eq $afterTransfer.drag -and $null -eq $afterLateUp.drag -and $same
$json=$result|ConvertTo-Json -Depth 8
$json|Set-Content -LiteralPath (Join-Path $output 'capture-transfer.json') -Encoding utf8
$json
