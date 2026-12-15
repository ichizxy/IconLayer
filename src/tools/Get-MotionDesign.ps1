#requires -Version 5.1
<#
.SYNOPSIS
List the ui-core registry in picker order, or resolve one -Design argument.
#>
[CmdletBinding(PositionalBinding=$false)]
param([ValidateNotNullOrEmpty()] [string] $Design)

$ErrorActionPreference = 'Stop'
# Read unquoted TSV as UTF-8 even on Windows PowerShell. Only registry IDs,
# never command-line arguments or labels, are used as directory names.
$rows = [IO.File]::ReadAllLines("$PSScriptRoot\..\src\ui_core\designs.tsv")
if ($rows[0] -cne "variant`tid`tlabel`tfamily`twallpaper_blur`tlegacy") { throw 'Invalid designs.tsv header.' }
$ids = @{}
$names = @{}
$registry = foreach ($row in $rows[1..($rows.Length - 1)]) {
    $fields = $row.Split("`t")
    $variant, $id, $label, $family, $blur, $legacy = $fields
    if ($fields.Count -ne 6 -or $variant -cnotmatch '\A[A-Z][A-Za-z0-9]*\z' -or
        $id -cnotmatch '\A[a-z][a-z0-9_]*\z' -or [string]::IsNullOrWhiteSpace($label) -or
        $family -cnotmatch '\A[A-Z][A-Za-z0-9]*\z' -or $blur -cnotin 'true','false' -or
        $legacy -cnotin 'true','false' -or $ids.ContainsKey($id) -or $names.ContainsKey($variant)) {
        throw "Invalid design in designs.tsv: $row"
    }
    $ids[$id] = $true
    $names[$variant] = $true
    [pscustomobject]@{
        variant = $variant; id = $id; label = $label; family = $family
        wallpaper_blur = $blur -ceq 'true'; legacy = $legacy -ceq 'true'
    }
}
if (!$Design) { return $registry }
$selected = @($registry | Where-Object { $_.variant.Equals($Design, [StringComparison]::OrdinalIgnoreCase) })
if ($selected.Count -ne 1) { throw "Choose a design: $($registry.variant -join ', ')." }
$selected[0]
