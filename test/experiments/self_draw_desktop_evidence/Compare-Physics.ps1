[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$root = Join-Path $project 'test/output/self-draw-desktop'
Add-Type -AssemblyName System.Drawing

function Open-Bitmap([string]$Name) {
    [Drawing.Bitmap]::new((Join-Path $root $Name))
}
function Bound([int[]]$Rect,[int]$X,[int]$Y) {
    $Rect[0]=[Math]::Min($Rect[0],$X); $Rect[1]=[Math]::Min($Rect[1],$Y)
    $Rect[2]=[Math]::Max($Rect[2],$X+1); $Rect[3]=[Math]::Max($Rect[3],$Y+1)
}
function Metric($A,$B,$BaseA,$BaseB, [int[]]$Rect, [bool]$Glyphs) {
    [int[]]$bboxA=@(2147483647,2147483647,0,0); [int[]]$bboxB=@(2147483647,2147483647,0,0)
    $countA=0; $countB=0; $diff=0; $union=0; $sad=0L; $darkA=0; $darkB=0
    for($y=$Rect[1];$y -lt $Rect[3];$y++) {
        for($x=$Rect[0];$x -lt $Rect[2];$x++) {
            $p=$A.GetPixel($x,$y); $q=$B.GetPixel($x,$y)
            $baseP=if($null -eq $BaseA){-14667712}else{$BaseA.GetPixel($x,$y).ToArgb()}
            $baseQ=if($null -eq $BaseB){-14667712}else{$BaseB.GetPixel($x,$y).ToArgb()}
            $inkA=$p.ToArgb() -ne $baseP; $inkB=$q.ToArgb() -ne $baseQ
            if($Glyphs) {
                if($p.G -lt 45 -or $p.B -lt 61){$darkA++}
                if($q.G -lt 45 -or $q.B -lt 61){$darkB++}
                $inkA=[Math]::Max([int]$p.R,[Math]::Max([int]$p.G,[int]$p.B)) -ge 160
                $inkB=[Math]::Max([int]$q.R,[Math]::Max([int]$q.G,[int]$q.B)) -ge 160
            }
            if($inkA){$countA++; Bound $bboxA $x $y}
            if($inkB){$countB++; Bound $bboxB $x $y}
            if($inkA -or $inkB){$union++}
            if($p.ToArgb() -ne $q.ToArgb()){
                $diff++; $sad += [Math]::Abs([int]$p.R-$q.R)+[Math]::Abs([int]$p.G-$q.G)+[Math]::Abs([int]$p.B-$q.B)
            }
        }
    }
    [ordered]@{
        roi=$Rect; nativeBounds=if($countA){$bboxA}else{$null}; selfdrawBounds=if($countB){$bboxB}else{$null};
        nativeForeground=$countA; selfdrawForeground=$countB; foregroundUnion=$union;
        differingPixels=$diff; meanAbsPerChannelOverRoi=[Math]::Round($sad/(3*[double](($Rect[2]-$Rect[0])*($Rect[3]-$Rect[1]))),3)
        darkerThanMatte=if($Glyphs){@($darkA,$darkB)}else{$null}
    }
}
function Sheet($A,$B,[int[]]$Rect,[string]$Name,[int]$Scale=3) {
    $w=$Rect[2]-$Rect[0]; $h=$Rect[3]-$Rect[1]
    $source=[Drawing.Rectangle]::new($Rect[0],$Rect[1],$w,$h)
    $dw=$w*$Scale; $dh=$h*$Scale; $gap=8
    $diff=[Drawing.Bitmap]::new($w,$h)
    $result=[Drawing.Bitmap]::new(3*$dw+2*$gap,$dh)
    $g=[Drawing.Graphics]::FromImage($result)
    try {
        for($y=0;$y -lt $h;$y++) {
            for($x=0;$x -lt $w;$x++) {
                $p=$A.GetPixel($Rect[0]+$x,$Rect[1]+$y); $q=$B.GetPixel($Rect[0]+$x,$Rect[1]+$y)
                $f=[Drawing.Color]::FromArgb(
                    [Math]::Min(255,3*[Math]::Abs([int]$p.R-$q.R)),[Math]::Min(255,3*[Math]::Abs([int]$p.G-$q.G)),[Math]::Min(255,3*[Math]::Abs([int]$p.B-$q.B)))
                $diff.SetPixel($x,$y,$f)
            }
        }
        $g.Clear([Drawing.Color]::FromArgb(45,45,48))
        $g.InterpolationMode=[Drawing.Drawing2D.InterpolationMode]::NearestNeighbor
        $g.PixelOffsetMode=[Drawing.Drawing2D.PixelOffsetMode]::Half
        $u=[Drawing.GraphicsUnit]::Pixel
        $g.DrawImage($A,[Drawing.Rectangle]::new(0,0,$dw,$dh),$source,$u)
        $g.DrawImage($B,[Drawing.Rectangle]::new($dw+$gap,0,$dw,$dh),$source,$u)
        $g.DrawImage($diff,[Drawing.Rectangle]::new(2*($dw+$gap),0,$dw,$dh),[Drawing.Rectangle]::new(0,0,$w,$h),$u)
        $result.Save((Join-Path $root "$Name.png"),[Drawing.Imaging.ImageFormat]::Png)
    } finally { $g.Dispose(); $result.Dispose(); $diff.Dispose() }
}

$nativeData=Get-Content -LiteralPath (Join-Path $root 'native-proxy.json') -Raw | ConvertFrom-Json
$selfData=Get-Content -LiteralPath (Join-Path $root 'state-selfdraw-normal.json') -Raw | ConvertFrom-Json
if($nativeData.window.dpi -ne $selfData.dpi -or ($nativeData.window.matte_rgb -join ',') -ne ($selfData.background.color -join ',') -or
    $selfData.selected.Count -ne 0 -or $null -ne $selfData.hover) { throw 'Matte, DPI and ordinary state must match.' }
$a=Open-Bitmap 'native-normal.bmp'; $b=Open-Bitmap 'selfdraw-normal.png'
$selA=Open-Bitmap 'native-selected.bmp'; $selB=Open-Bitmap 'selfdraw-selected.png'
try {
    foreach($im in @($a,$b,$selA,$selB)) {
        if($im.Width -lt 115 -or $im.Height -lt 1200) { throw 'Expected full matched physical-pixel captures.' }
        if($im.GetPixel(115,10).ToArgb() -ne -14667712){throw 'Captured background is not RGB(32,48,64)'}
    }
    $results = foreach($item in ($selfData.items | Sort-Object id)) {
        $native = $nativeData.items | Where-Object name -CEQ $item.name
        if(!$native){throw "Missing exact native name: $($item.name)"}
        $top=[int]$item.cell[1]
        [ordered]@{
            name=$item.name; cell=$item.cell; nativeIconRect=$native.icon; selfdrawIconRect=$item.icon; nativeLabelRect=$native.label; selfdrawLabelRect=$item.label;
            icon=(Metric $a $b $null $null @(0,($top+3),115,($top+81)) $false)
            glyphs=(Metric $a $b $null $null @(0,($top+81),115,($top+139)) $true)
        }
    }
    $selection=Metric $selA $selB $a $b @(0,2,115,150) $false
    Sheet $a $b @(0,0,115,585) 'pixels-first-four-3x'
    Sheet $a $b @(0,144,115,292) 'pixels-shortcut-3x'
    Sheet $a $b @(0,1049,115,1198) 'pixels-transparent-ico-3x'
    Sheet $selA $selB @(0,0,115,140) 'pixels-focused-selection-3x'
    $report=[ordered]@{physicalDpi=$selfData.dpi; backgroundRgb=$selfData.background.color; cells=$results; focusedSelection=$selection;
       definitions='Bounds use half-open physical-pixel rectangles. Icon foreground is any pixel differing from matte; glyphs use max RGB >=160, shadow count uses G<45 or B<61. The difference panel uses 3× absolute per-channel difference and nearest-neighbour display scaling.'}
    $report|ConvertTo-Json -Depth 9|Set-Content (Join-Path $root 'pixel-metrics.json') -Encoding utf8
    $report.cells | ForEach-Object { [pscustomobject]@{name=$_.name; iconDiff=$_.icon.differingPixels; glyphDiff=$_.glyphs.differingPixels; darker=($_.glyphs.darkerThanMatte -join '/')} }
} finally {foreach($im in @($a,$b,$selA,$selB)){$im.Dispose()}}
