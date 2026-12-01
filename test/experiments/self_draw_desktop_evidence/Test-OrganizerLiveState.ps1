# This state check requires a deliberately started production takeover and two
# uniquely named, known disposable LNKs. It performs no window or mouse input.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Manifest,
    [Parameter(Mandatory)][ValidateSet('Observe','Catalogue','Arrange','Visibility','OleWitness','CleanReferences')][string]$Phase,
    [string]$Observer
)
$ErrorActionPreference = 'Stop'
$manifestFile = Get-Item -LiteralPath $Manifest
if ($manifestFile.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Manifest is a reparse point' }
$f = Get-Content -LiteralPath $manifestFile.FullName -Raw | ConvertFrom-Json
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$release = Join-Path $repo 'target/desktop-drawing-organizer/release/desktop-drawing.exe'
if ($f.exe -ne $release) { throw 'This script only calls the dedicated production Release path' }
if ($f.tag -notmatch '^DDLive-[a-f0-9]{8}$' -or $f.token -notmatch '^[a-f0-9]{32}$' -or $f.tag -ne ('DDLive-' + $f.token.Substring(0, 8))) {
    throw 'Not a scoped LIVE fixture'
}
$desktop = [Environment]::GetFolderPath('DesktopDirectory')
if (![IO.Path]::IsPathFullyQualified($desktop) -or [IO.DriveInfo]::new([IO.Path]::GetPathRoot($desktop)).DriveType -ne [IO.DriveType]::Fixed) {
    throw 'Desktop is not unambiguously local'
}
for ($dir = [IO.DirectoryInfo]::new($desktop); $dir; $dir = $dir.Parent) {
    if (!$dir.Exists -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Desktop ancestor is not plain/local' }
}
foreach ($var in @('OneDrive','OneDriveConsumer','OneDriveCommercial')) {
    $sync = [Environment]::GetEnvironmentVariable($var)
    if ($sync -and ($desktop -eq $sync -or $desktop.StartsWith($sync.TrimEnd('\') + '\',[StringComparison]::OrdinalIgnoreCase))) {
        throw 'Desktop is a sync root'
    }
}
foreach ($key in @('a','b')) {
    $path = Join-Path $desktop ($f.tag + '-' + $key.ToUpperInvariant() + '.lnk')
    if ($path -ne $f.$key) { throw 'Fixture path does not match its exact desktop identity' }
    $asset = Get-Item -LiteralPath $path
    if ($asset.PSIsContainer -or ($asset.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Fixture source changed type' }
}

function Read-Pair {
    $rows = @(Get-CimInstance Win32_Process -Filter "Name='desktop-drawing.exe'")
    if ($rows.Count -ne 2 -or @($rows | Where-Object ExecutablePath -ne $f.exe).Count) { throw 'Expected just the verified frozen Release pair' }
    $main = @($rows | Where-Object { $_.ProcessId -eq $f.main -and $_.CommandLine.EndsWith('--takeover-desktop') })
    $guard = @($rows | Where-Object { $_.ParentProcessId -eq $f.main -and $_.CommandLine.EndsWith('--internal-takeover-guard') })
    if ($main.Count -ne 1 -or $guard.Count -ne 1) { throw 'Unexpected main or recovery-owner PID' }
    [ordered]@{ main = $main[0].ProcessId; guard = $guard[0].ProcessId; image = $main[0].ExecutablePath }
}
function Invoke-Desktop([string[]]$argsList) {
    $pi = [Diagnostics.ProcessStartInfo]::new([string]$f.exe)
    foreach ($arg in $argsList) { $pi.ArgumentList.Add($arg) }
    $pi.UseShellExecute = $false; $pi.RedirectStandardOutput = $true
    $pi.RedirectStandardError = $true; $pi.CreateNoWindow = $true
    $p = [Diagnostics.Process]::Start($pi)
    try {
        $o = $p.StandardOutput.ReadToEndAsync(); $e = $p.StandardError.ReadToEndAsync()
        if (!$p.WaitForExit(5500)) { throw 'Release CLI timed out' }
        if ($p.ExitCode -ne 0) { throw "Release CLI failed: $($e.GetAwaiter().GetResult())" }
        $o.GetAwaiter().GetResult() | ConvertFrom-Json
    } finally { $p.Dispose() }
}
function Snapshot {
    Invoke-Desktop @('--organizer','{"version":1,"op":"snapshot"}')
}
function Set-Visibility([bool]$visible) {
    $req = @{version=1;op='set_visibility';visible=$visible} | ConvertTo-Json -Compress
    $result = Invoke-Desktop @('--organizer',$req)
    if (!$result.ok -or $result.content_visible -ne $visible) { throw 'Shared visibility did not change' }
    $result
}
function Commit($state,$command) {
    $request = @{ version=1; op='commit'; if_revision=$state.snapshot.revision; command=$command } | ConvertTo-Json -Compress -Depth 15
    $result = Invoke-Desktop @('--organizer',$request)
    if (!$result.ok) { throw 'Organizer rejected fixture command' }
    $result
}
function Only-Item($state,[string]$src) {
    $hits = @($state.snapshot.items | Where-Object source -eq $src)
    if ($hits.Count -gt 1) { throw 'Ambiguous source in snapshot' }
    if ($hits.Count -eq 1) { $hits[0] }
}
function Ole-Paths {
    $root = Join-Path $env:TEMP ('m1-shell-canary-' + $f.token)
    if ($f.root -ne $root -or $f.source -ne (Join-Path $root 'Source') -or $f.destination -ne (Join-Path $root 'Destination') -or
        $f.proof_marker -ne (Join-Path $root 'open.jsonl')) { throw 'Manual endpoints do not match the fixture root' }
    foreach ($path in @($root,$f.source,$f.destination)) {
        $info = Get-Item -LiteralPath $path
        if (!$info.PSIsContainer -or ($info.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Fixture directory was replaced' }
    }
    $name = $f.tag + '-OLE.lnk'
    @{ source = Join-Path $f.source $name; copy = Join-Path $f.destination $name }
}
function Stable([string]$src,[bool]$expected,$b,$a) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $s = Snapshot
        if ($s.visibility_layers -ne 2) { throw 'Two-layer organizer disappeared' }
        if ((Only-Item $s $f.b | ConvertTo-Json -Compress -Depth 10) -ne ($b | ConvertTo-Json -Compress -Depth 10)) { throw 'Control B changed in refresh' }
        if ((Only-Item $s $f.a | ConvertTo-Json -Compress -Depth 10) -ne ($a | ConvertTo-Json -Compress -Depth 10)) { throw 'Fixture A changed in refresh' }
        $match = Only-Item $s $src
        if ([bool]$match -eq $expected) { return @{ appears = [bool]$match; revision = $s.snapshot.revision; elapsed_ms = $timer.ElapsedMilliseconds } }
        Start-Sleep -Milliseconds 350
    } while ($timer.ElapsedMilliseconds -lt 9000)
    throw "Explorer catalogue did not converge to expected present=$expected"
}
function Save-Evidence([string]$stage,$extra) {
    $s = Snapshot
    $ours = @($s.snapshot.boxes | Where-Object title -eq $f.tag)
    $out = [ordered]@{
        stage = $stage; pair = Read-Pair; status = Invoke-Desktop @('--status-desktop')
        visibility_layers = $s.visibility_layers; revision = $s.snapshot.revision; content_visible = $s.content_visible
        a = Only-Item $s $f.a; b = Only-Item $s $f.b; owned_containers = $ours
        geometry = @($s.ui.boxes | Where-Object id -in $ours.id); extra = $extra
    }
    $name = "$($f.main)-$stage.json"
    $out | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $manifestFile.DirectoryName $name) -Encoding utf8
    $out | ConvertTo-Json -Depth 20
}

$null = Read-Pair
$s = Snapshot
$a = Only-Item $s $f.a; $b = Only-Item $s $f.b
if (!$a -or !$b -or $s.visibility_layers -ne 2) { throw 'Expected both fixture sources in primary model and two live layers' }
$ours = @($s.snapshot.boxes | Where-Object title -eq $f.tag)
switch ($Phase) {
    'Observe' { Save-Evidence 'observation' @{} }
    'Catalogue' {
        $fresh = Join-Path $desktop ($f.tag + '-Refresh-' + [guid]::NewGuid().ToString('N') + '.lnk')
        [IO.File]::Copy($f.b,$fresh,$false)
        $identity = Get-Item -LiteralPath $fresh
        try {
            $added = Stable $fresh $true $b $a
        } finally {
            $current = Get-Item -LiteralPath $fresh -ErrorAction SilentlyContinue
            if ($current -and $current.CreationTimeUtc -eq $identity.CreationTimeUtc -and $current.LastWriteTimeUtc -eq $identity.LastWriteTimeUtc -and
                $current.Length -eq $identity.Length -and !($current.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                Remove-Item -LiteralPath $fresh
            } elseif ($current) {
                throw 'Exact disposable refresh fixture changed; did not remove'
            }
        }
        $removed = Stable $fresh $false $b $a
        Start-Sleep -Seconds 2
        Save-Evidence 'catalogue' @{ created = $added; removed = $removed; source_disappeared = !(Test-Path -LiteralPath $fresh); b_preserved=$true }
    }
    'Arrange' {
        if ($ours.Count -or $a.home.kind -ne 'desktop' -or $b.home.kind -ne 'desktop') { throw 'Fixture already arranged or ownership unexpected' }
        $s = Commit $s @{ kind='add_box'; title=$f.tag; bounds=@{ x=710; y=380; width=264; height=236 } }
        $new = @($s.snapshot.boxes | Where-Object title -eq $f.tag)
        if ($new.Count -ne 1) { throw 'Did not create exactly the requested fixture box' }
        $s = Commit $s @{ kind='place_items'; items=@(@{item=$a.id}); home=@{kind='box'; box_id=$new[0].id} }
        $s = Commit $s @{ kind='place_items'; items=@(@{item=$b.id; position=@{x=1003;y=495}}); home=@{kind='desktop'} }
        $s = Commit $s @{ kind='set_box_bounds'; id=$new[0].id; bounds=@{x=895;y=390;width=264;height=236} }
        if ((Only-Item $s $f.a).home.box_id -ne $new[0].id -or (Only-Item $s $f.b).home.kind -ne 'desktop') { throw 'Owned fixture placement did not commit' }
        Save-Evidence 'agent-arrangement' @{ initiated_by='official live CLI, not pointer'; box_id=$new[0].id }
    }
    'Visibility' {
        if (!$Observer) { throw 'Pass the read-only fixture observer for visibility evidence' }
        $observerPath = (Get-Item -LiteralPath $Observer).FullName
        function Layers([string]$stage) {
            $out = & $observerPath --organizer-live $manifestFile.FullName observe
            if ($LASTEXITCODE -ne 0) { throw 'Read-only native layer witness failed' }
            $out | Set-Content -LiteralPath (Join-Path $manifestFile.DirectoryName "$($f.main)-$stage.json") -Encoding utf8
            $out | ConvertFrom-Json
        }
        if (!$s.content_visible) { throw 'Preserve the existing hidden state; cannot start visibility exercise' }
        $before = Layers 'visibility-before'
        if (!@($before.fixtures | Where-Object rgb_hit_screen).Count) { throw 'No known fixture pixels exposed before visibility test' }
        try {
            $hidden = Set-Visibility $false
            Start-Sleep -Milliseconds 250
            $after = Layers 'visibility-hidden'
        } finally {
            $restored = Set-Visibility $true
        }
        Start-Sleep -Milliseconds 250
        $again = Layers 'visibility-restored'
        if ($hidden.visibility_layers -ne 2 -or $hidden.snapshot.revision -ne $s.snapshot.revision -or
            $restored.snapshot.revision -ne $s.snapshot.revision -or @($after.fixtures | Where-Object rgb_hit_screen).Count -or
            (($before.taskbars | ConvertTo-Json -Compress) -ne ($after.taskbars | ConvertTo-Json -Compress)) -or
            (($before.taskbars | ConvertTo-Json -Compress) -ne ($again.taskbars | ConvertTo-Json -Compress)) -or
            (($before.fixtures | ConvertTo-Json -Compress -Depth 10) -ne ($again.fixtures | ConvertTo-Json -Compress -Depth 10))) {
            throw 'Visibility witness does not match both axes: fixture pixels and unchanged layout/taskbars'
        }
        Save-Evidence 'agent-visibility' @{initiated_by='official live CLI, not pointer'; actual_fixture_pixels_hidden=$true; taskbars_preserved=$true}
    }
    'OleWitness' {
        $ole = Ole-Paths
        $item = Only-Item $s $ole.source
        $sourceExists = Test-Path -LiteralPath $ole.source -PathType Leaf
        $destExists = Test-Path -LiteralPath $ole.copy -PathType Leaf
        $bytesMatch = $false
        if ($sourceExists -and $destExists) {
            $src = Get-Item -LiteralPath $ole.source
            $dst = Get-Item -LiteralPath $ole.copy
            if (($src.Attributes -bor $dst.Attributes) -band [IO.FileAttributes]::ReparsePoint) { throw 'OLE evidence path replaced with a reparse point' }
            $bytesMatch = [System.Linq.Enumerable]::SequenceEqual[byte]([IO.File]::ReadAllBytes($ole.source),[IO.File]::ReadAllBytes($ole.copy))
        }
        $opens = @()
        if (Test-Path -LiteralPath $f.proof_marker -PathType Leaf) {
            $marker = Get-Item -LiteralPath $f.proof_marker
            if ($marker.Length -gt 4096 -or ($marker.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Canary marker changed unexpectedly' }
            $opens = @(Get-Content -LiteralPath $f.proof_marker | ConvertFrom-Json | Where-Object token -eq $f.token)
        }
        $sync = @(Select-String -LiteralPath (Join-Path $manifestFile.DirectoryName 'restart.stdout.txt') -SimpleMatch '"event":"explorer_background_sync"' |
            ForEach-Object {$_.Line | ConvertFrom-Json})
        Save-Evidence 'manual-readback' @{
            reference = $item; exact_source_in_box = ($item.external_reference -and $item.home.kind -eq 'box' -and $item.home.box_id -in $ours.id)
            source_exists = $sourceExists; copy_exists = $destExists; exact_copy_bytes = $bytesMatch
            canary_events = $opens; background_syncs = $sync; input_method = 'human; readback only'
        }
    }
    'CleanReferences' {
        $ole = Ole-Paths
        $external = Only-Item $s $ole.source
        if ($external) {
            if (!$external.external_reference -or $external.home.kind -ne 'box' -or $external.home.box_id -notin $ours.id) {
                throw 'Fixture external reference no longer resolves to the owned test box'
            }
            $s = Commit $s @{kind='forget_external';item=$external.id}
            $ours = @($s.snapshot.boxes | Where-Object title -eq $f.tag)
        }
        if ($ours.Count -gt 1) { throw 'Ambiguous fixture box' }
        if ($ours.Count -eq 1) {
            if (@($ours[0].members | Where-Object { $_ -notin @($a.id,$b.id) }).Count) { throw 'Box has an unrecognized member; stop' }
            $null = Commit $s @{kind='dissolve_box';id=$ours[0].id}
        }
        Save-Evidence 'references-clean' @{}
    }
}
