#requires -Version 5.1
<#
.SYNOPSIS
Run the portable package's isolated regression, not a daily-use release gate.
.EXAMPLE
powershell.exe -NoProfile -NonInteractive -File 'D:\Portable package\Test-IconLayer.ps1' -Only sync
.PARAMETER Only
all (default), portable, model, compare, sync, layout, previews or visual.
All selections require the portable check. Visual requires two monitors.
.DESCRIPTION
Use a fresh powershell.exe or pwsh.exe process with -NoProfile in a local,
writable test folder outside the trusted package. Each run creates a unique
subfolder with an empty working directory. No PATH search for icon-layer.exe.
Local evidence may contain generated files and witness receipts; share only
the sanitized report.json. The performance and real-desktop checks are separate.
#>
[CmdletBinding(PositionalBinding=$false)]
param([string] $Only = 'all')

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 1.0

# Each name maps to exactly one public switch. The portable check always runs
# first, even when selecting one other check. Nothing supplied by a caller is
# passed to the program.
$checks = [ordered]@{
    portable = '--check-portable'
    model    = '--check-model'
    compare  = '--compare'
    sync     = '--check-sync'
    layout   = '--check-layout'
    previews = '--check-layout-previews'
    visual   = '--check-visual'
}

function Get-Scenarios($name) {
    switch ($name) {
        portable { 'portable-ready' }
        model    { 'model labels','model selection','model layout','model mixed selection','simulated topology' }
        compare  { 'selected-0','selected-1' }
        sync {
            'union noop add rename write delete reappear hardlink pressed burst watch-loss watch-next offline impostor reconnect image unresolved unavailable redirect shared-root split merge split-again case-alias case-split' -split ' '
            foreach ($step in 'initial','rewrite','hidden','visible') { "outside-$step-before"; "outside-$step-after" }
        }
        layout {
            'name type size modified wheel history auto hidden shown offline-show manual two scale disconnected stamp-missing stamp-return restart recovery defaults dense-drop dense-restart' -split ' '
        }
        previews {
            foreach ($prefix in 'preview','shell-preview') {
                foreach ($case in 'parallel','unwritable','reload','lost-write','future') { "$prefix-$case" }
            }
        }
        visual {
            'native-144','private-hwnd'
            foreach ($dpi in 96,120,144,168,192) {
                foreach ($case in 'shell','alpha','unicode','dark','light','pattern','gdi-no-dwm-simulation','states','contrast-simulation','expand') { "$case-$dpi" }
                "shortcut-$($dpi / 2)px"
            }
            foreach ($size in '1920x1080','2560x1440','3840x2160') {
                foreach ($scale in '96to192','120to144','144to168','168to120','192to96') { "sim-$size-$scale" }
            }
            'physical-work-areas'
        }
    }
}

function Assert-PlainPath([string]$path) {
    if ($path -notmatch '^[a-z]:\\') { throw 'local_path_required' }
    $part = $path.Substring(0,3)
    foreach ($item in $path.Substring(3).Split('\')) {
        $part = [IO.Path]::Combine($part,$item)
        if ([IO.File]::GetAttributes($part) -band [IO.FileAttributes]::ReparsePoint) { throw 'reparse_point' }
    }
}

function Read-Evidence([string]$root, [string]$relative) {
    # Never follow a path provided by a diagnostic, including an ADS or a junction.
    if ($relative -cnotmatch '^target/(portable-ready\.json|(?:sync|visual|layout|icon-check)-[a-fA-F0-9-]+/[a-z0-9-]+\.png)$') {
        throw 'invalid_evidence_path'
    }
    $file = [IO.Path]::Combine($root,$relative.Replace('/','\'))
    Assert-PlainPath $file
    if ($relative -ceq 'target/portable-ready.json') {
        return [IO.File]::ReadAllText($file).Trim()
    }
    if (!('System.Drawing.Image' -as [type])) { Add-Type -AssemblyName System.Drawing }
    $stream = [IO.File]::OpenRead($file)
    $data = [IO.MemoryStream]::new()
    try {
        # pixels.rs writes non-interlaced RGB8 PNGs. GDI+ alone accepts a
        # truncated IDAT with a copied IEND; require every scanline too.
        $reader = [IO.BinaryReader]::new($stream)
        $header = $reader.ReadBytes(33)
        if ([BitConverter]::ToString($header,0,16) -ne '89-50-4E-47-0D-0A-1A-0A-00-00-00-0D-49-48-44-52' -or
            [BitConverter]::ToString($header,24,5) -ne '08-02-00-00-00') { throw 'invalid_png' }
        $w = [Net.IPAddress]::NetworkToHostOrder([BitConverter]::ToInt32($header,16))
        $h = [Net.IPAddress]::NetworkToHostOrder([BitConverter]::ToInt32($header,20))
        if ($w -lt 16 -or $h -lt 16 -or $w -gt 32768 -or $h -gt 32768 -or $w*$h -gt 67108864) { throw 'invalid_png' }
        while ($stream.Length - $stream.Position -gt 12) {
            $n = [Net.IPAddress]::NetworkToHostOrder($reader.ReadInt32())
            if ($n -lt 0 -or $n -gt $stream.Length-$stream.Position-20 -or $data.Length+$n -gt 256MB -or
                [Text.Encoding]::ASCII.GetString($reader.ReadBytes(4)) -cne 'IDAT') { throw 'invalid_png' }
            $data.Write($reader.ReadBytes($n),0,$n)
            $stream.Position += 4
        }
        if ([BitConverter]::ToString($reader.ReadBytes(12)) -ne '00-00-00-00-49-45-4E-44-AE-42-60-82') { throw 'invalid_png' }
        $data.Position = 2 # skip zlib header
        $inflate = [IO.Compression.DeflateStream]::new($data,[IO.Compression.CompressionMode]::Decompress)
        try {
            $buffer = New-Object byte[] 65536
            $left = (3*$w+1)*$h
            do { $count = $inflate.Read($buffer,0,$buffer.Length); $left -= $count } while ($count -and $left -ge 0)
            if ($left -ne 0) { throw 'invalid_png' }
        } finally { $inflate.Dispose() }
        $stream.Position = 0
        $image = [Drawing.Image]::FromStream($stream,$false,$true)
        $image.Dispose()
    } catch { throw 'invalid_png' }
    finally { $stream.Dispose(); $data.Dispose() }
}

function Test-Integer($v) {
    return ($v -is [int] -or ($v -is [long] -and $v -ge [int]::MinValue -and $v -le [int]::MaxValue))
}

function Assert-Vector($v,$size=-1) {
    if ($v -isnot [array] -or ($size -ge 0 -and $v.Count -ne $size)) { throw 'invalid_vector' }
    foreach ($n in $v) { if (!(Test-Integer $n)) { throw 'invalid_integer' } }
}

function Confirm-Portable([string]$line) {
    $info = ConvertFrom-Json -InputObject $line
    if (!$line.StartsWith('{') -or $info.check -isnot [string] -or $info.check -cne 'portable' -or
        $info.status -isnot [string] -or $info.status -cne 'pass' -or $info.root -isnot [string] -or
        $info.root -cne 'test' -or !(Test-Integer $info.schema) -or $info.schema -ne 1) {
        throw 'portable_contract_missing'
    }
}

function Get-Picture($name, $case, $row, $visualRoot) {
    $path = $row.evidence
    if ($path -isnot [string]) { throw 'invalid_evidence_path' }
    switch ($name) {
        previews {
            if ($path -cnotmatch '^target/layout-[A-Fa-f0-9-]{36}/$') { throw 'invalid_preview_directory' }
            if ($case -clike '*-lost-write') { return $path }
            return "$path$case.png"
        }
        sync {
            $leaf = $case -creplace '^(outside-.+)-(before|after)$','$1'
            if ($path -cnotmatch "^target/sync-[0-9-]+/$leaf\.png$") { throw 'wrong_sync_picture' }
        }
        layout {
            if ($path -cnotmatch "^target/layout-[a-fA-F0-9-]{36}/$case\.png$") { throw 'wrong_layout_picture' }
        }
        visual {
            $leaf = switch -Regex ($case) {
                '^native-144$'      { 'native-vs-preview' }
                '^private-hwnd$'    { 'preview' }
                '^(shell|alpha|unicode|gdi-no-dwm-simulation)-(\d+)$' { "dark-$($Matches[2])" }
                '^shortcut-(\d+)px$' { "shortcut-$($Matches[1])" }
                '^contrast-simulation-(\d+)$' { "contrast-$($Matches[1])" }
                '^expand-(\d+)$'    { "expanded-$($Matches[1])" }
                default             { $case }
            }
            if ($path -cne "$leaf.png" -or $visualRoot -cnotmatch '^target/visual-[0-9-]+$') { throw 'wrong_visual_picture' }
            return "$visualRoot/$path"
        }
    }
    return $path
}

# Project only the measurements emitted by the fixture. Unknown nested
# properties, diagnostics and shell labels never enter report.json.
function Get-Measurement($kind, $value) {
    $fields = switch ($kind) {
        layout { 'view id_xy_dpi focus selection' }
        sync   { 'generation offline items frames selected anchor focus thumbnail_rgb' }
        link   { 'visible bound_current thumbnail_hit rgb handle_current directory_bytes alias_bytes by_path_bytes directory_hidden alias_hidden by_path_hidden ms' }
        wanted { 'visible rgb automatic' }
        default {
            if ($value -isnot [string] -or $value -cnotmatch '^[A-Za-z0-9_ ,:;.<>=/%+(){}\[\]-]{1,1024}$' -or
                $value -match ':/|//|\.\./') { throw 'unsafe_measurement' }
            return $value
        }
    }
    $result = [ordered]@{}
    foreach ($field in $fields.Split(' ')) {
        $v = $value.$field
        switch -Regex ($field) {
            '^(offline|visible|automatic|bound_current|thumbnail_hit|handle_current|.*_hidden)$' {
                if ($v -isnot [bool]) { throw 'invalid_flag' }
            }
            'rgb$' { if ($v -isnot [string] -or $v -cnotmatch '^[0-9a-f]{6}([0-9a-f]{2})?$') { throw 'invalid_color' } }
            '^view$' { if ($v -isnot [string] -or $v -cnotmatch '^View \{[A-Za-z ,:()]+\}$') { throw 'invalid_view' } }
            '^id_xy_dpi$' {
                if ($v -isnot [array]) { throw 'invalid_layout' }
                foreach ($point in $v) { Assert-Vector $point 4 }
            }
            '^(selection|selected|anchor|focus)$' {
                if ($field -eq 'focus' -and $kind -eq 'layout') {
                    if (!(Test-Integer $v)) { throw 'invalid_focus' }
                } else { Assert-Vector $v }
            }
            default { if (!(Test-Integer $v)) { throw 'invalid_integer' } }
        }
        $result[$field] = $v
    }
    return $result
}

function Read-Environment($item,$rows) {
    if ($item.name -eq 'sync') {
        $envRow = @($rows | Where-Object { $_.sync -ceq 'environment' })
        if ($envRow.Count -ne 1) { throw 'sync_scope_missing' }
        $e = $envRow[0]
        Assert-Vector $e.canvas 2
        if ($e.namespace -isnot [string] -or $e.namespace -cne 'controlled' -or !(Test-Integer $e.dpi) -or $e.dpi -le 0) { throw 'invalid_sync_scope' }
        $item.environment = @{ namespace='controlled'; canvas=$e.canvas; dpi=$e.dpi }
    } elseif ($item.name -eq 'visual') {
        $envRow = @($rows | Where-Object { $_.check -ceq 'visual' -and $_.environment -ceq 'private_sta' })
        if ($envRow.Count -ne 1) { throw 'visual_scope_missing' }
        $e = $envRow[0]
        if ($e.screen_capture -isnot [bool] -or $e.screen_capture -or $e.simulate_no_overlay -isnot [bool] -or
            $e.root -isnot [string] -or $e.root -cnotmatch '^target/visual-[0-9-]+$') { throw 'invalid_visual_scope' }
        $item.environment = @{ scope='private_sta'; root=$e.root; simulateNoOverlay=$e.simulate_no_overlay }
        $item.screens = @()
        foreach ($m in $rows | Where-Object { $_.environment -ceq 'physical_work_area' }) {
            Assert-Vector $m.rect 4
            if (!(Test-Integer $m.screen) -or $m.screen -lt 0 -or $m.screen -in $item.screens.screen -or
                !(Test-Integer $m.dpi) -or $m.dpi -le 0 -or $m.rect[2] -le $m.rect[0] -or $m.rect[3] -le $m.rect[1]) { throw 'invalid_screen' }
            $item.screens += @{ screen=$m.screen; rect=$m.rect; dpi=$m.dpi }
        }
    }
}

function Read-Scenarios($item,$root,$rows) {
    $name = $item.name
    $key = switch ($name) { previews {'preview'} visual {'case'} default {$name} }
    foreach ($row in $rows) {
        $case = $row.$key
        if (!$case -or !$row.status) { continue }
        $linkBlocked = $name -eq 'sync' -and $case -ceq 'outside-link' -and $row.status -ceq 'blocked'
        if ($case -isnot [string] -or ($case -cnotin $item.expected -and !$linkBlocked) -or $case -cin $item.actual.case -or
            $row.status -isnot [string] -or $row.status -cnotin 'pass','blocked','fail' -or $row.reason -isnot [string] -or
            $row.evidence -isnot [string] -or ($name -eq 'visual' -and ($row.check -isnot [string] -or $row.check -cne 'visual'))) {
            throw 'unexpected_or_incomplete_case'
        }
        $kind = $name
        if ($linkBlocked) { $kind = 'text' } elseif ($name -eq 'sync' -and $case -clike 'outside-*') { $kind = 'link' }
        $expect = switch ($kind) {
            visual { Get-Measurement text $row.expect }
            link { Get-Measurement wanted $row.expected }
            default { Get-Measurement text $row.expected }
        }
        $actual = Get-Measurement $kind $row.actual
        $reason = ''
        if ($row.status -ceq 'fail') { $reason = 'check_failed' }
        elseif ($row.status -ceq 'blocked') {
            if ($linkBlocked) { $reason = 'cannot_create_fixture_link' }
            elseif ($name -eq 'sync' -and $case -ceq 'case-alias') { $reason = 'fixture root alias unsupported' }
            elseif ($name -eq 'visual' -and $case -ceq 'physical-work-areas') { $reason = 'requires_two_monitors' }
            elseif ($name -eq 'visual' -and $case -clike 'shortcut-*') { $reason = 'requires_visible_shell_overlay' }
            if (!$reason -or $row.reason -cne $reason) { throw 'invalid_block' }
        } elseif ($row.reason) { throw 'contradictory_status' }
        $picture = $null
        if ($row.evidence) {
            $picture = Get-Picture $name $case $row $item.environment.root
            if ($picture.EndsWith('/')) {
                # The two lost-write cases preserve the owner store, no screenshot.
                Assert-PlainPath ([IO.Path]::Combine($root,$picture.Replace('/','\')))
            } else { Read-Evidence $root $picture }
        } elseif ($row.status -ceq 'pass') { throw 'evidence_missing' }
        $item.actual += @{ case=$case; status=$row.status; expected=$expect; actual=$actual; evidence=$picture; reason=$reason }
    }
}

# Read only this process's stdout. Never forward free-form paths, receiver
# arguments or raw stderr to the report.
function Confirm-Result($item, $root, $output) {
    $name = $item.name
    $lines = @($output -split '\r?\n' | Where-Object { $_.Trim() })
    if (!$lines.Count) { throw 'empty_stdout' }
    if ($name -ceq 'portable') {
        Confirm-Portable $lines[-1]
        if (@($lines -cmatch '"status"\s*:\s*"(fail|blocked|skipped|not_tested)"').Count) { throw 'negative_status' }
        $file = 'target/portable-ready.json'
        Confirm-Portable (Read-Evidence $root $file)
        $item.actual += @{ case='portable-ready'; status='pass'; schema=1; root='test'; evidence=$file }
    } else {
        $rows = @($lines -cmatch '^\{' | ForEach-Object { ConvertFrom-Json -InputObject $_ })
        $workers = switch ($name) { model {0} layout {4} previews {2} default {1} }
        $scope = '{"scope":"owned_non_input_desktop","window":"RustIconLayer.Preview","global_input":false}'
        # An off-line negative-control recording uses "visual-empty". It is
        # never a public switch or accepted as a passing visual check.
        $worker = $name
        if ($name -eq 'visual' -and $lines -cmatch '^\{"visual-empty":"private_process"') { $worker = 'visual-empty' }
        $item.workerExits = @($rows | Where-Object { $_.$worker -ceq 'worker_exit' } | ForEach-Object {
            if (!(Test-Integer $_.exit)) { throw 'invalid_worker_exit' }
            $_.exit
        })
        $timeout = @($rows | Where-Object { $_.timeout -eq $true }).Count -gt 0
        try {
            Read-Environment $item $rows
            if ($name -notin 'model','compare') { Read-Scenarios $item $root $rows }
        } finally {
            if ($timeout) { throw 'worker_timeout' }
        }
        $failed = @($item.actual | Where-Object { $_.status -ceq 'fail' })
        $blocked = @($item.actual | Where-Object { $_.status -ceq 'blocked' })
        if ($failed.Count) { $item.firstFailure = $failed[0].case; throw 'negative_status' }
        $code = 0
        $status = 'pass'
        if ($blocked.Count) {
            $code = switch ($blocked[0].reason) {
                requires_two_monitors {77}
                requires_visible_shell_overlay {78}
                cannot_create_fixture_link {1}
                'fixture root alias unsupported' {1}
            }
            $status = if ($code -eq 1) { 'fail' } else { 'blocked' }
        }
        $exit = '{"' + $worker + '":"worker_exit","exit":' + $code + ',"timeout":false}'
        if ($name -eq 'visual') {
            if ($item.environment.simulateNoOverlay -ne ($worker -eq 'visual-empty') -or
                ($worker -eq 'visual-empty' -and $code -ne 78)) { throw 'unexpected_visual_mode' }
            if ($item.screens.Count -lt 1 -or (($item.screens.Count -eq 1) -ne ('requires_two_monitors' -cin $blocked.reason))) {
                throw 'physical_monitors_missing'
            }
        }
        if ($item.workerExits.Count -ne $workers -or @($lines -ceq $exit).Count -ne $workers -or
            @($lines -ceq $scope).Count -ne $workers -or
            @($rows | Where-Object { $_.$worker -ceq 'private_process' -and (Test-Integer $_.pid) -and $_.pid -gt 0 }).Count -ne $workers) {
            throw 'private_worker_incomplete'
        }
        if ($name -in 'sync','layout' -and $lines[-2] -cne ('{"' + $name + '":"teardown","stage":"desktop_closed"}')) {
            throw 'desktop_close_missing'
        }
        $end = '{"check":"' + $item.option + '","status":"' + $status + '"}'
        if ($name -ceq 'compare') { $end = $exit }
        if ($lines[-1] -cne $end -or @($lines -ceq $end).Count -ne 1) { throw 'completion_missing' }
        $bad = @($rows | Where-Object { $_.status -and $_.status -cne 'pass' })
        if (!$blocked.Count -and $bad.Count) { throw 'negative_status' }
        if ($blocked.Count) {
            if ($bad.Count -ne (1+$blocked.Count) -or $item.exitCode -ne $code) { throw 'inconsistent_block' }
            if ($name -eq 'visual' -and $item.actual.Count -ne $item.expected.Count) { throw 'required_cases_missing' }
            if ($name -eq 'sync') {
                # The fixture stops at case-alias or before its first outside-link phase.
                $stop = if ($blocked[0].case -ceq 'case-alias') { 'case-alias' } else { 'outside-initial-before' }
                $prefix = [array]::IndexOf($item.expected,$stop)
                if ($blocked.Count -ne 1 -or $item.actual.Count -ne $prefix + 1 -or
                    $item.actual[-1].status -cne 'blocked' -or
                    ($item.actual.case[0..($prefix-1)] -join ',') -cne ($item.expected[0..($prefix-1)] -join ',')) {
                    throw 'required_cases_missing'
                }
            }
            throw ('blocked_' + $blocked[0].reason.Replace(' ','_'))
        }
        if ($name -ceq 'model') {
            foreach ($case in $item.expected) {
                $tests = @($lines -cmatch "^PASS $($case): [^\\:]+$")
                if ($tests.Count -ne 1) { throw 'model_case_missing' }
                $item.actual += @{ case=$case; status='pass'; actual=$tests[0] }
            }
        } elseif ($name -ceq 'compare') {
            if ($lines[-2] -cne 'PASS native bounds and RGB comparison (left native / right custom)') { throw 'comparison_incomplete' }
            Assert-PlainPath "$root\target"
            $dirs = @([IO.Directory]::GetDirectories("$root\target",'icon-check-*'))
            if ($dirs.Count -ne 1) { throw 'comparison_folder_missing' }
            $picture = 'target/' + [IO.Path]::GetFileName($dirs[0]) + '/native-vs-preview.png'
            Read-Evidence $root $picture
            foreach ($id in 0,1) {
                $tests = @($lines -cmatch "^selected=$($id): ")
                if ($tests.Count -ne 1 -or $tests[0] -cnotmatch '^selected=[01]: native=(\[[\w: {},-]+\]) custom=\1; RGB=#([a-f0-9]{6})/#([a-f0-9]{6}); mean channel error=(\d+\.\d{3})$') {
                    throw 'comparison_measurement_missing'
                }
                if ([double]$Matches[4] -gt 4) { throw 'comparison_mae' }
                foreach ($offset in 0,2,4) {
                    if ([Math]::Abs([Convert]::ToInt32($Matches[2].Substring($offset,2),16) - [Convert]::ToInt32($Matches[3].Substring($offset,2),16)) -gt 2) { throw 'comparison_rgb' }
                }
                $item.actual += @{ case="selected-$id"; status='pass'; expected='equal bounds, RGB delta <=2, MAE <4 before rounding'; actual=$tests[0]; evidence=$picture }
            }
        }
    }
    if ($item.exitCode -ne 0) { throw 'nonzero_exit' }
    if ($item.actual.Count -ne $item.expected.Count) { throw 'required_cases_missing' }
    $item.status = 'pass'
    $item.reason = ''
}

# Process.Kill(entireProcessTree) is absent on Windows PowerShell and can
# miss an exiting parent. Attach the fresh, anonymous job *at creation*.
# Only the two private pipes are inherited; no global PID/name-based cleanup.
function Initialize-JobRunner($tempDir) {
    if ('IconLayerJob' -as [type]) { throw 'fresh_process_required' }
    $tmp = $env:TMP
    $temp = $env:TEMP
    $compiler = @{}
    try {
        # Windows PowerShell's system C# compiler uses temporary files.
        if ($PSVersionTable.PSVersion.Major -eq 5) {
            $env:TMP = $env:TEMP = $tempDir
            $compiler.ReferencedAssemblies = @('System.dll','System.Core.dll')
        }
        Add-Type @compiler -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using Microsoft.Win32.SafeHandles;

public sealed class IconLayerJob {
    [StructLayout(LayoutKind.Sequential)] struct Startup {
        public int Size; public IntPtr Reserved, Desktop, Title;
        public int X, Y, Width, Height, Columns, Rows, Attr, Flags;
        public short Show, N; public IntPtr Data, Input, Output, Error, Attributes;
    }
    [StructLayout(LayoutKind.Sequential)] struct Child {
        public IntPtr Process, Thread; public int Pid, Tid;
    }
    const string K = "kernel32.dll";
    [DllImport(K)] static extern SafeFileHandle CreateJobObjectW(IntPtr attr, IntPtr name);
    [DllImport(K)] static extern bool SetInformationJobObject(SafeFileHandle j, int kind, byte[] data, int n);
    [DllImport(K)] static extern bool QueryInformationJobObject(SafeFileHandle j, int kind, [Out] uint[] data, int n, IntPtr used);
    [DllImport(K)] static extern bool TerminateJobObject(SafeFileHandle j, uint code);
    [DllImport(K)] static extern bool InitializeProcThreadAttributeList(IntPtr list, int count, int flags, ref IntPtr n);
    [DllImport(K)] static extern bool UpdateProcThreadAttribute(IntPtr list, int flags, IntPtr key, IntPtr value, IntPtr n, IntPtr prev, IntPtr size);
    [DllImport(K)] static extern void DeleteProcThreadAttributeList(IntPtr list);
    [DllImport(K, CharSet=CharSet.Unicode, ExactSpelling=true)] static extern bool CreateProcessW(
        string file, StringBuilder args, IntPtr p, IntPtr t, bool inherit, int flags, byte[] env, string cwd, ref Startup si, out Child child);
    [DllImport(K)] static extern uint WaitForSingleObject(IntPtr h, int ms);
    [DllImport(K)] static extern bool GetExitCodeProcess(IntPtr h, out int code);
    [DllImport(K)] static extern bool CloseHandle(IntPtr h);

    static void Require(bool ok) { if (!ok) throw new InvalidOperationException(); }
    static byte[] EnvironmentBlock(string root) {
        var vars = new SortedDictionary<string,string>(StringComparer.OrdinalIgnoreCase);
        foreach (System.Collections.DictionaryEntry entry in Environment.GetEnvironmentVariables())
            vars[(string)entry.Key] = (string)entry.Value;
        vars["ICON_LAYER_TEST_ROOT"] = root;
        vars["TMP"] = vars["TEMP"] = Path.Combine(root, "cwd");
        var block = new StringBuilder();
        foreach (var v in vars) block.Append(v.Key).Append('=').Append(v.Value).Append('\0');
        return Encoding.Unicode.GetBytes(block.Append('\0').ToString());
    }
    static Child Start(string exe, string option, string root, SafeFileHandle job, IntPtr stdout, IntPtr stderr) {
        IntPtr zero = IntPtr.Zero, n = zero;
        InitializeProcThreadAttributeList(zero, 2, 0, ref n);
        var list = Marshal.AllocHGlobal(n);
        var handles = GCHandle.Alloc(new[] { job.DangerousGetHandle(), stdout, stderr }, GCHandleType.Pinned);
        bool ready = false;
        try {
            Require(ready = InitializeProcThreadAttributeList(list, 2, 0, ref n));
            var ptr = handles.AddrOfPinnedObject();
            Require(UpdateProcThreadAttribute(list,0,(IntPtr)0x2000D,ptr,(IntPtr)IntPtr.Size,zero,zero)); // JOB_LIST
            Require(UpdateProcThreadAttribute(list,0,(IntPtr)0x20002,ptr+IntPtr.Size,(IntPtr)(2*IntPtr.Size),zero,zero)); // HANDLE_LIST
            var si = new Startup { Size=Marshal.SizeOf(typeof(Startup)), Flags=256, Output=stdout, Error=stderr, Attributes=list };
            Child child;
            Require(CreateProcessW(exe,new StringBuilder("icon-layer.exe "+option),zero,zero,true,0x08080400,
                EnvironmentBlock(root),Path.Combine(root,"cwd"),ref si,out child));
            return child;
        } finally {
            if (ready) DeleteProcThreadAttributeList(list);
            handles.Free(); Marshal.FreeHGlobal(list);
        }
    }
    public string Output;
    public int ExitCode;
    public bool Timeout;
    public uint TotalProcesses, ActiveAtExit;
    public IconLayerJob(string exe, string option, string root, int ms) {
        using (var job=CreateJobObjectW(IntPtr.Zero,IntPtr.Zero))
        using (var stdout=new AnonymousPipeServerStream(PipeDirection.In,HandleInheritability.Inheritable))
        using (var stderr=new AnonymousPipeServerStream(PipeDirection.In,HandleInheritability.Inheritable)) {
            // JOBOBJECT_EXTENDED_LIMIT_INFORMATION: LimitFlags = KILL_ON_JOB_CLOSE.
            var limits = new byte[IntPtr.Size==8 ? 144 : 112];
            limits[17] = 0x20;
            Require(SetInformationJobObject(job,9,limits,limits.Length));
            var p=Start(exe,option,root,job,stdout.ClientSafePipeHandle.DangerousGetHandle(),stderr.ClientSafePipeHandle.DangerousGetHandle());
            try {
                stdout.DisposeLocalCopyOfClientHandle(); stderr.DisposeLocalCopyOfClientHandle();
                var read=new StreamReader(stdout,new UTF8Encoding(false,true)).ReadToEndAsync();
                var drain=stderr.CopyToAsync(Stream.Null);
                uint wait=WaitForSingleObject(p.Process,ms);
                if (wait==258) { Timeout=true; Require(TerminateJobObject(job,124)); wait=WaitForSingleObject(p.Process,5000); }
                Require(wait==0 && GetExitCodeProcess(p.Process,out ExitCode));
                var counts=new uint[12]; // JOBOBJECT_BASIC_ACCOUNTING_INFORMATION.ActiveProcesses
                for (int i=0; i<100; i++) {
                    Require(QueryInformationJobObject(job,1,counts,48,IntPtr.Zero));
                    if (counts[10]==0) break;
                    Thread.Sleep(20);
                }
                TotalProcesses=counts[9];
                ActiveAtExit=counts[10];
                Require(ActiveAtExit==0 && read.Wait(2000) && drain.Wait(2000));
                Output=read.Result;
            } finally { CloseHandle(p.Thread); CloseHandle(p.Process); }
        }
    }
}
'@
    } finally {
        if ($PSVersionTable.PSVersion.Major -eq 5) { $env:TMP = $tmp; $env:TEMP = $temp }
    }
}

function Get-Failure($failure) {
    if ($failure.Exception.Message -cmatch '^[a-z][a-z0-9_]+$') { return $failure.Exception.Message }
    if ($failure.Exception.GetBaseException() -is [IO.FileNotFoundException] -or
        $failure.Exception.GetBaseException() -is [IO.DirectoryNotFoundException]) { return 'evidence_missing' }
    return 'invalid_output_or_io'
}

function Invoke-Check($item, $exe, $root) {
    $item.status = 'failed'
    $item.reason = 'launch_or_cleanup_failed'
    try {
        $proc = [IconLayerJob]::new($exe,$item.option,$root,$item.timeoutMs)
        $item.exitCode = $proc.ExitCode
        $item.job = @{ total=$proc.TotalProcesses; activeAtExit=$proc.ActiveAtExit }
        if ($proc.Timeout -or $proc.ExitCode -eq 124) { $item.status = 'timeout'; $item.reason = 'process_timeout'; return }
    } catch { return }
    try { Confirm-Result $item $root $proc.Output }
    catch {
        $item.reason = Get-Failure $_
        $item.status = switch -Regex ($item.reason) {
            'timeout' { 'timeout' }
            '^blocked_' { 'blocked' }
            'missing|incomplete|^empty_stdout$' { 'missing' }
            default { 'failed' }
        }
    }
}

$run = 'verify-' + [guid]::NewGuid().ToString('N')
$report = [ordered]@{
    schema=1; scope='isolated_regression'; dailyUse='not_evaluated'
    separate=@('performance_and_idle_cpu','real_desktop_coexistence_drag_and_recovery')
    environment=@{ windows=[Environment]::OSVersion.Version.ToString(); powershell=$PSVersionTable.PSVersion.ToString()
        os64=[Environment]::Is64BitOperatingSystem; host64=[Environment]::Is64BitProcess }
    startedUtc=[DateTime]::UtcNow.ToString('o'); run=$run
    checks=@(); status='failed'; reason='separate_writable_cwd_required'
}
$root = $null
$lock = $null
try {
    $base = $PWD.ProviderPath
    Assert-PlainPath $base
    Assert-PlainPath $PSScriptRoot
    if ([IO.DriveInfo]::new($base.Substring(0,3)).DriveType.ToString() -notin 'Fixed','Removable','Ram') { throw 'local_path_required' }
    if (("$base\").StartsWith("$PSScriptRoot\",[StringComparison]::OrdinalIgnoreCase)) { throw 'separate_writable_cwd_required' }
    $root = (New-Item -ItemType Directory -Path ([IO.Path]::Combine($base,$run))).FullName
    Assert-PlainPath $root
    $cwd = [IO.Directory]::CreateDirectory("$root\cwd").FullName
    Assert-PlainPath $cwd
    if ($Only -cne 'all' -and $Only -cnotin $checks.Keys) { throw 'unknown_check' }
    foreach ($name in $checks.Keys) {
        if ($name -cne 'portable' -and $Only -cnotin 'all',$name) { continue }
        $option = $checks[$name]
        $report.checks += [ordered]@{
            name=$name; command="icon-layer.exe $option"; option=$option; expected=@(Get-Scenarios $name)
            actual=@(); status='not_run'; reason='prerequisite_not_met'; exitCode=$null; workerExits=@()
            timeoutMs=if ($name -in 'layout','visual') {150000} else {45000}
        }
    }
    $exe = [IO.Path]::Combine($PSScriptRoot,'icon-layer.exe')
    if (![IO.File]::Exists($exe)) { throw 'executable_missing' }
    Assert-PlainPath $exe
    $lock = [IO.File]::OpenRead($exe)
    $report.executableBytes = $lock.Length
    # Pre-filter legacy packages only. The actual gate requires this run's
    # process exit, final JSON AND freshly produced portable-ready.json.
    $image = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe))
    if (!$image.Contains('ICON_LAYER_TEST_ROOT') -or !$image.Contains('portable-ready.json')) { throw 'unsupported_binary' }
    $image = $null
    $report.reason = 'job_support_unavailable'
    Initialize-JobRunner $cwd
    $report.reason = 'required_check_incomplete'
    foreach ($item in $report.checks) {
        Invoke-Check $item $exe $root
        if ($item.status -eq 'timeout' -or $item.reason -eq 'launch_or_cleanup_failed' -or
            ($item.name -eq 'portable' -and $item.status -ne 'pass')) { break }
    }
    if ($report.checks.Count -gt 0 -and !@($report.checks | Where-Object { $_.status -ne 'pass' }).Count) {
        $report.status = 'pass'
        $report.reason = ''
    }
} catch {
    $failure = Get-Failure $_
    if ($failure -ne 'invalid_output_or_io') { $report.reason = $failure }
} finally {
    if ($lock) { $lock.Dispose() }
}
$report.finishedUtc = [DateTime]::UtcNow.ToString('o')
$report.evidence = $null
if ($root) {
    try {
        Assert-PlainPath $root
        $file = [IO.File]::Open("$root\report.json",[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try {
            $report.evidence = "$run/report.json"
            $bytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-Json $report -Depth 14))
            $file.Write($bytes,0,$bytes.Length)
        } finally { $file.Dispose() }
    } catch { $report.evidence = $null; $report.status = 'failed'; $report.reason = 'report_write_failed' }
}
# Windows PowerShell 5.1 otherwise selects nulls from an OrderedDictionary.
[pscustomobject]$report | Select-Object scope,status,dailyUse,reason,evidence | ConvertTo-Json -Compress
if ($report.status -ne 'pass') { exit 1 }
exit 0

