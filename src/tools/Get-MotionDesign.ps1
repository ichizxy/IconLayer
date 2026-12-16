#requires -Version 5.1
<#
.SYNOPSIS
List resolved comparison tracks, or resolve one -Design argument.
#>
[CmdletBinding(PositionalBinding=$false)]
param([ValidateNotNullOrEmpty()] [string] $Design)

$ErrorActionPreference = 'Stop'
# Mirror ui_core/build.rs without requiring Cargo during tab completion.
# Only registry IDs, never arguments or labels, become directory names.
$rows = [IO.File]::ReadAllLines("$PSScriptRoot\..\src\ui_core\designs.tsv")
if ($rows[0] -cne "theme`tid`tlabel`twallpaper_blur" -or $rows.Length -notin (3..10)) {
    throw 'Expected designs.tsv header and 2-9 packages.'
}
$ids = @{}
$names = @{}
$labels = @{}
$registry = for ($i = 1; $i -lt $rows.Length; $i++) {
    $row = $rows[$i]
    $fields = $row.Split("`t")
    $theme, $id, $label, $blur = $fields
    if ($fields.Count -ne 4 -or $theme -cnotmatch '\A[A-Z][A-Za-z0-9]*\z' -or
        $theme -cin 'Self','ALL' -or $id -cin 'day','night','builtin','custom','beautified' -or
        $id -cnotmatch '\A[a-z][a-z0-9_]*\z' -or [string]::IsNullOrWhiteSpace($label) -or
        $blur -cnotin 'true','false' -or $labels.ContainsKey($label) -or
        $ids.ContainsKey($id) -or $names.ContainsKey($theme) -or
        ($i -eq 1 -and ($theme -cne 'Default' -or $id -cne 'default')) -or
        ($i -eq 2 -and ($theme -cne 'Native' -or $id -cne 'native' -or $blur -cne 'false'))) {
        throw "Invalid theme in designs.tsv: $row"
    }
    if (![IO.File]::Exists("$PSScriptRoot\..\src\ui_core\themes\$id.rs")) {
        throw "Missing theme package: themes/$id.rs"
    }
    $ids[$id] = $true
    $names[$theme] = $true
    $labels[$label] = $true
    if ($i -eq 2) {
        [pscustomobject]@{
            variant = $theme; id = $id; label = $label
            wallpaper_blur = $false; theme = $id; scheme = $null
        }
        continue
    }
    foreach ($slot in 'Day','Night') {
        $key = $slot.ToLowerInvariant()
        $title = if ($slot -eq 'Day') { '白天' } else { '黑夜' }
        [pscustomobject]@{
            variant = if ($i -eq 1) { $slot } else { "$theme$slot" }
            id = if ($i -eq 1) { $key } else { "${id}_$key" }
            label = if ($i -eq 1) { $title } else { "$label$title" }
            wallpaper_blur = $blur -ceq 'true'; theme = $id; scheme = $slot
        }
    }
}
if (!$Design) { return $registry }
$selected = @($registry | Where-Object { $_.variant.Equals($Design, [StringComparison]::OrdinalIgnoreCase) })
if ($selected.Count -ne 1) { throw "Choose a design: $($registry.variant -join ', ')." }
$selected[0]
