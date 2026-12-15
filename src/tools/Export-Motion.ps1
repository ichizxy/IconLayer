#requires -Version 5.1
<#
.SYNOPSIS
Render Board/Canvas or quick-style controls on a private, non-input desktop.
.EXAMPLE
.\src\tools\Export-Motion.ps1 -Design Frost -Video
.EXAMPLE
.\src\tools\Export-Motion.ps1 -Design Liquid -Palette
.EXAMPLE
$run = .\src\tools\Export-Motion.ps1 -Fps 144 -Dpi 120
Import-Csv "$run\frames.csv" | Where-Object scene -eq reverse
.EXAMPLE
$run = .\src\tools\Export-Motion.ps1 -Compare -Palette
Invoke-Item "$run\index.html"
.DESCRIPTION
Returns a new directory with PNG frames and an offline viewer (index.html).
Board/Canvas also records CPU timings in frames.csv. -Palette uses a fixed
120 Hz, 144 DPI sequence. Choose one -Design (default Island) or use
-Compare to render island, deck and index in separate
subdirectories on one timeline. -Video adds motion.mp4 per track with FFmpeg.
#>
[CmdletBinding(DefaultParameterSetName='Board', PositionalBinding=$false)]
param(
    [Parameter(ParameterSetName='Board')]
    [ValidateRange(60,240)] [int] $Fps = 120,
    [Parameter(ParameterSetName='Board')]
    [ValidateSet(96,120,144,168,192)] [int] $Dpi = 144,
    [Parameter(Mandatory,ParameterSetName='Palette')] [switch] $Palette,
    [ArgumentCompleter({ param($command,$parameter,$word) (& "$PSScriptRoot\Get-MotionDesign.ps1").variant -like "$word*" })]
    [ValidateScript({ [bool](& "$PSScriptRoot\Get-MotionDesign.ps1" -Design $_) })]
    [string] $Design = 'Island',
    [switch] $Compare,
    [switch] $Video
)

$ErrorActionPreference = 'Stop'
if ($Compare -and $PSBoundParameters.ContainsKey('Design')) {
    throw 'Choose one -Design or use -Compare for the original three tracks.'
}
$registry = @(& "$PSScriptRoot\Get-MotionDesign.ps1")
$tracks = if ($Compare) {
    $registry | Where-Object legacy
} else {
    $registry | Where-Object variant -eq $Design
}
if (!$tracks) { throw 'No matching motion design.' }
$designs = @($tracks.id)

function Get-TrackPath([string] $Directory, [string] $Design) {
    if ($Compare) { return Join-Path $Directory $Design }
    return $Directory
}

function Test-Frames([string] $Directory, [int] $Count) {
    $name = if ($Palette) { 'palette-{0:D3}.png' } else { 'frame-{0:D4}.png' }
    $files = @(Get-ChildItem -LiteralPath $Directory -File -Filter '*.png' | Sort-Object Name)
    if ($Count -lt 2 -or $files.Count -ne $Count) { throw "Incomplete frame set: $Directory" }
    for ($i = 0; $i -lt $Count; $i++) {
        if ($files[$i].Name -cne ($name -f $i) -or !$files[$i].Length) {
            throw "Missing or empty frame $i in $Directory."
        }
    }
}

function Write-Viewer([string] $Directory) {
    # Keep file:// playback independent of fetch. Only embed registry names,
    # typed numbers and known scene IDs, never arbitrary paths or CSV text.
    $data = [ordered]@{ hz = $Fps; dpi = $Dpi; palette = [bool]$Palette; tracks = @(); scenes = @() }
    $data.knownIds = @($registry.id)
    $baseline = $null
    if ($Palette) {
        # Input edges in settings/containers/palette/tests.rs::palette_frames.
        $data.count = 360
        $data.scenes = @(
            @(0,'ready'), @(12,'open'), @(24,'interrupt'), @(33,'reopen'),
            @(85,'style2'), @(139,'slide'), @(183,'reverse'), @(206,'release'),
            @(235,'style3'), @(315,'close')
        )
    }
    foreach ($theme in $tracks) {
        $id = $theme.id
        $dir = Get-TrackPath $Directory $id
        $track = [ordered]@{ id = $id; label = $theme.label }
        $data.tracks += $track
        if ($Palette) { Test-Frames $dir $data.count; continue }

        $rows = @(Import-Csv -LiteralPath "$dir\frames.csv")
        if (!$baseline) { $data.count = $rows.Count }
        if ($rows.Count -ne $data.count) { throw "Mismatched track length: $id" }
        Test-Frames $dir $data.count
        $previous = ''
        $track.cpu = @(for ($i = 0; $i -lt $rows.Count; $i++) {
            $row = $rows[$i]
            if ($row.frame -cne "$i" -or $row.sample_hz -cne "$Fps" -or $row.dpi -cne "$Dpi" -or
                $row.scene -cnotmatch '\A(ready|page|fold|peek|retract|open|dock|sweep|reverse|leave|return|rest)\z' -or
                $row.at_us -cnotmatch '\A[0-9]+\z' -or $row.total_us -cnotmatch '\A[0-9]+\.[0-9]\z') {
                throw "Invalid $id frames.csv at sample $i."
            }
            if ($baseline -and ($row.at_us -cne $baseline[$i].at_us -or $row.scene -cne $baseline[$i].scene)) {
                throw "Timeline mismatch in $id at sample $i."
            }
            if (!$baseline -and $previous -cne $row.scene) {
                $data.scenes += ,@($i, $row.scene)
                $previous = $row.scene
            }
            [decimal]$row.total_us
        })
        if (!$baseline) { $baseline = $rows }
    }

    $json = ConvertTo-Json -InputObject $data -Depth 4 -Compress
    # A display name must never terminate the inline script element.
    $json = $json.Replace('<', '\u003c')
    $template = [IO.File]::ReadAllText("$PSScriptRoot\motion-viewer.html")
    $bytes = [Text.Encoding]::UTF8.GetBytes($template.Replace('/*MOTION_DATA*/', $json))
    $out = [IO.File]::Open("$Directory\index.html", [IO.FileMode]::CreateNew)
    try { $out.Write($bytes, 0, $bytes.Length) } finally { $out.Dispose() }
}

if ($Video) {
    $encoder = Get-Command ffmpeg.exe -CommandType Application -ErrorAction SilentlyContinue
    if (!$encoder) { throw 'FFmpeg not found. Omit -Video for PNG frames and index.html.' }
}
$previousHz = $env:ICON_LAYER_MOTION_HZ
$previousDpi = $env:ICON_LAYER_MOTION_DPI
$previousCompare = $env:ICON_LAYER_MOTION_COMPARE
$previousDesign = $env:ICON_LAYER_MOTION_DESIGN
$previousCapture = $env:ICON_LAYER_CONTAINERS_CAPTURE
$previousPalette = $env:ICON_LAYER_PALETTE_FRAMES
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..\..')
try {
    $root = [IO.Directory]::CreateDirectory((Join-Path $PWD 'target'))
    if ($root.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Expected a local project target directory.' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $captures = @($designs[0])
    if ($Palette) {
        $case = 'settings::containers::palette::tests::palette_frames'
        $pattern = 'palette-%03d.png'
        $run = (New-Item -ItemType Directory -Path 'target' -Name "palette-$([guid]::NewGuid().ToString('N'))").FullName
        $captures = $designs
        $env:ICON_LAYER_PALETTE_FRAMES = '1'
    } else {
        $case = 'check::visual::motion::export'
        $pattern = 'frame-%04d.png'
        $run = $null
        $env:ICON_LAYER_MOTION_HZ = $Fps
        $env:ICON_LAYER_MOTION_DPI = $Dpi
        $env:ICON_LAYER_MOTION_COMPARE = if ($Compare) { '1' } else { $null }
    }
    # Board reuses one warm sample set. Each palette needs its own HWND.
    foreach ($id in $captures) {
        $env:ICON_LAYER_MOTION_DESIGN = $id
        if ($Palette) {
            $env:ICON_LAYER_CONTAINERS_CAPTURE = if ($Compare) {
                (New-Item -ItemType Directory -Path $run -Name $id).FullName
            } else { $run }
        }
        $log = & cargo test --release --manifest-path src/Cargo.toml --target-dir $target --offline --locked -j2 `
            $case -- --exact --nocapture --test-threads=1
        $exitCode = $LASTEXITCODE
        $reported = @()
        foreach ($line in $log) {
            # libtest can prefix the first design with "test ... ... ".
            if ($line -cmatch '(?:^|\s)design=(\w+)$') { $reported += $Matches[1] }
            if (!$Palette -and $line -cmatch '^motion_capture=(target/motion-[0-9]+-[0-9]+(-[0-9]+)?)$') {
                $run = (Resolve-Path -LiteralPath $Matches[1]).ProviderPath
            } elseif ($Palette) {
                Write-Verbose $line
            } else {
                Write-Host $line
            }
        }
        $closed = $log -cmatch ('"unit":"desktop_closed","test":"' + $case + '"')
        if ($exitCode -ne 0 -or !$run -or ($Palette -and !$closed)) {
            throw "Motion export did not complete ($case, cargo $exitCode)."
        }
        if (!$Palette -and ($reported -join ',') -cne ($tracks.variant -join ',')) {
            throw "Unexpected motion designs: '$($reported -join ',')'; expected '$($tracks.variant -join ',')'."
        }
    }
    Write-Viewer $run
    if ($Video) {
        foreach ($id in $designs) {
            $dir = Get-TrackPath $run $id
            & $encoder.Source -hide_banner -loglevel error -nostdin -n -framerate $Fps -threads 2 `
                -i "$dir\$pattern" -vf 'pad=ceil(iw/2)*2:ceil(ih/2)*2' -c:v libx264 -threads 2 -preset fast -crf 14 `
                -pix_fmt yuv420p -movflags +faststart "$dir\motion.mp4"
            if ($LASTEXITCODE -ne 0) { throw "Encoding failed for $id. PNG frames and index.html: $run" }
        }
    }
    $run
} finally {
    $env:ICON_LAYER_MOTION_DESIGN = $previousDesign
    if ($Palette) {
        $env:ICON_LAYER_CONTAINERS_CAPTURE = $previousCapture
        $env:ICON_LAYER_PALETTE_FRAMES = $previousPalette
    } else {
        $env:ICON_LAYER_MOTION_HZ = $previousHz
        $env:ICON_LAYER_MOTION_DPI = $previousDpi
        $env:ICON_LAYER_MOTION_COMPARE = $previousCompare
    }
    Pop-Location
}
