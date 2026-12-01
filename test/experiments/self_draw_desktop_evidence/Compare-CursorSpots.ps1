[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$out=Join-Path $project 'test/output/self-draw-desktop/cursor-drag-check'
Add-Type -AssemblyName System.Drawing
function Pixels([string]$Reference,[string]$Candidate) {
    $a=[Drawing.Bitmap]::new((Join-Path $out $Reference))
    $b=[Drawing.Bitmap]::new((Join-Path $out $Candidate))
    try {
        if($a.Width -ne $b.Width -or $a.Height -ne $b.Height){throw 'Sample dimensions do not match'}
        $different=0; $sum=0L; $peak=0
        for($y=0;$y -lt $a.Height;$y++){for($x=0;$x -lt $a.Width;$x++){
            $c=$a.GetPixel($x,$y);$d=$b.GetPixel($x,$y)
            if($c.ToArgb() -ne $d.ToArgb()){$different++}
            foreach($v in [Math]::Abs([int]$c.R-$d.R),[Math]::Abs([int]$c.G-$d.G),[Math]::Abs([int]$c.B-$d.B)){
                $sum+=$v; $peak=[Math]::Max($peak,$v)
            }
        }}
        [ordered]@{width=$a.Width;height=$a.Height;changedPixels=$different;peakDifferencePerChannel=$peak;meanAbsoluteDifferencePerChannel=[Math]::Round($sum/(3.0*$a.Width*$a.Height),6)}
    } finally {$a.Dispose();$b.Dispose()}
}
$before=Get-Content -LiteralPath (Join-Path $out 'native-before.json') -Raw|ConvertFrom-Json
$rows=foreach($phase in 'candidate-before-message','candidate-after-message','native-after'){
    $observed=Get-Content -LiteralPath (Join-Path $out "$phase.json") -Raw|ConvertFrom-Json
    if(($observed.point -join ',') -ne ($before.point -join ',')){throw 'Samples did not use the same screen point'}
    [ordered]@{
        phase=$phase;point=$observed.point;route=$observed.desktop_hit_class
        sameCursorHandle=$observed.active_cursor_handle -eq $before.active_cursor_handle
        sameCursorFlags=$observed.active_cursor_flags -eq $before.active_cursor_flags
        sameCursorDimensionsAndHotspot=($observed.cursor_shape_bounds_and_hotspot -join ',') -eq ($before.cursor_shape_bounds_and_hotspot -join ',')
        sameOverlayWindowRows=($observed.animation_windows|ConvertTo-Json -Depth 5 -Compress) -ceq ($before.animation_windows|ConvertTo-Json -Depth 5 -Compress)
        cursorDrawIconEx=(Pixels 'native-before-cursor.png' "$phase-cursor.png")
        screenCropWithoutHardwareCursor=(Pixels 'native-before-overlay.png' "$phase-overlay.png")
    }
}
[ordered]@{reference='native-before';scope='65×65 screen pixels from CopyFromScreen (no hardware cursor); system cursor separately rendered from the observed handle using DrawIconEx animation frame index 0';comparisons=$rows}|ConvertTo-Json -Depth 7|Tee-Object -FilePath (Join-Path $out 'same-point-comparison.json')
