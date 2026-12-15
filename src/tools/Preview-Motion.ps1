#requires -Version 5.1

<#
.SYNOPSIS
Try the native shelf and Dock without taking over the desktop.
.EXAMPLE
.\src\tools\Preview-Motion.ps1
.EXAMPLE
.\src\tools\Preview-Motion.ps1 -Wallpaper
.PARAMETER Wallpaper
Instead of the sample scene, open a temporary Frost lens that requests
frames from a recognized wallpaper player. Drag the top bar, press
Space to compare with sampling off, and Esc to close. This does not
enable wallpaper blur on the desktop.
.DESCRIPTION
By default, try Frost with sample data. Use the selector or press
1/2/3/4/5 for Island, Deck, Index, Frost or Liquid (numpad works too).
Press L to switch the sample background (except in high contrast).
F3 opens global settings. Right-click a panel or press F2, then use
the Quick Style button beside OK. Edits last only for this session.
Tab moves between panels and controls. Left/Right switch grid pages;
Space folds or expands the grid. In Island, Frost or Liquid, hover
a folded grid and scroll to preview another page. Drag a grip, tab or icon.
F5 restores the sample layout, local styles and dusk background,
keeping global settings including the design. See Export-Motion.ps1
for frame export.
#>
[CmdletBinding(PositionalBinding=$false)]
param([switch]$Wallpaper)

$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..\..')
try {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $mode = if ($Wallpaper) { '--preview-wallpaper' } else { '--preview-motion' }
    & cargo run --release --manifest-path src/Cargo.toml --target-dir $target --offline --locked -j2 --bin icon-layer '--' $mode
    if ($LASTEXITCODE -ne 0) { throw 'Motion preview did not complete.' }
} finally {
    Pop-Location
}
