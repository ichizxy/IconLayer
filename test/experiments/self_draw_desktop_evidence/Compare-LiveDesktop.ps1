[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$out = Join-Path $project 'test/output/self-draw-desktop/real-desktop-test'
$model = Join-Path $out 'model-replay'
$native = Get-Content -LiteralPath (Join-Path $out 'real-live.json') -Raw | ConvertFrom-Json
$probe = Get-Content -LiteralPath (Join-Path $out 'real-preflight.json') -Raw | ConvertFrom-Json
$replay = Get-Content -LiteralPath (Join-Path $model 'paired-preview-replay.json') -Raw | ConvertFrom-Json
if ($probe.dpi -ne $replay.projection.dpi -or $native.preview_fixture_child -cne $replay.retained_fixture) { throw 'Different capture/fixture/profile generation' }
Add-Type -AssemblyName System.Drawing
$iconSize = [int]$replay.projection.grid.icon_size
$geometry = for($i=0;$i -lt 3;$i++) {
    $sample = $native.geometry[$i]
    $preview = $replay.projection.items[$i]
    if (($sample.cell[0..1] -join ',') -ne ($preview.cell -join ',')) { throw 'Projection and native cell do not coincide' }
    $label = $sample.item
    $img=[Drawing.Bitmap]::new((Join-Path $out "real-$($label.ToLowerInvariant())-normal.bmp"))
    try {
        $source = [IO.File]::ReadAllBytes((Join-Path $model "preview-$label-icon.bgra"))
        if ($source.Length -ne $iconSize*$iconSize*4) { throw 'Invalid preview source tile dimensions' }
        $left = [int]$preview.icon[0]-[int]$sample.cell[0]; $top=[int]$preview.icon[1]-[int]$sample.cell[1]
        if ($left -lt 0 -or $top -lt 0 -or $left+$iconSize -gt $img.Width -or $top+$iconSize -gt $img.Height) { throw 'Tile does not fit the saved live crop' }
        $opaque=0; $different=0; $abs=0L; $peak=0
        for($y=0;$y -lt $iconSize;$y++) { for($x=0;$x -lt $iconSize;$x++) {
            $offset=($y*$iconSize+$x)*4
            if ($source[$offset+3] -ne 255) {continue}
            $opaque++
            $p=$img.GetPixel($left+$x,$top+$y)
            $dr=[Math]::Abs([int]$p.R-[int]$source[$offset+2]); $dg=[Math]::Abs([int]$p.G-[int]$source[$offset+1]); $db=[Math]::Abs([int]$p.B-[int]$source[$offset])
            if($dr -or $dg -or $db){$different++}
            $abs+=$dr+$dg+$db; $peak=[Math]::Max($peak,[Math]::Max($dr,[Math]::Max($dg,$db)))
        }}
        if(!$opaque){throw 'No opaque raster pixels'}
        $hit = $preview.hit_icon
        $union=@([Math]::Min($hit[0],$preview.hit_label[0]),[Math]::Min($hit[1],$preview.hit_label[1]),[Math]::Max($hit[2],$preview.hit_label[2]),[Math]::Max($hit[3],$preview.hit_label[3]))
        [ordered]@{item=$label;actualUiaItemBounds=$sample.uia_list_item_bounds;previewIconLabelHitUnion=$union;previewLabelRect=$preview.label;previewLabelLines=$preview.label_lines;opaqueSourcePixels=$opaque;rgbDifferentOpaquePixels=$different;opaqueMeanAbsPerChannel=[Math]::Round($abs/(3.0*$opaque),6);opaquePeakChannelDifference=$peak}
    } finally { $img.Dispose() }
}
$events = foreach($stage in @('plain_click_A','ctrl_click_B','ctrl_click_selected_B','shift_click_B','marquee_wide_move','marquee_narrow_move','marquee_released','right_click_A_then_dismiss','double_click_C_then_close')) {
    $previewStage = switch ($stage) {
        'right_click_A_then_dismiss' {'right_click_A_menu'}
        'double_click_C_then_close' {'double_click_C_up_2'}
        default {$stage}
    }
    $n=$native.events|Where-Object stage -ceq $stage
    $p=$replay.events|Where-Object stage -ceq $previewStage
    if(!$n -or !$p) {continue}
    [ordered]@{stage=$stage;nativeSelection=$n.fixture_selection;previewSelection=$p.fixture_selection;nativeFocus=$n.focus;previewFocus=$p.focus;nativeAnchor=$n.anchor;previewAnchor=$p.anchor;nativeCapture=$n.capture;previewTracking=$p.tracking;previewAction=$p.action}
}
$report=[ordered]@{dpi=$probe.dpi;scope='Screen RGB of actual Explorer versus opaque pixels of exact fixture assets loaded by preview model; no transparent or wallpaper comparison, no window opened by replay';geometry=$geometry;events=$events}
$report|ConvertTo-Json -Depth 9|Set-Content -LiteralPath (Join-Path $model 'paired-comparison.json') -Encoding utf8
$report.geometry|ForEach-Object{[pscustomobject]$_}
