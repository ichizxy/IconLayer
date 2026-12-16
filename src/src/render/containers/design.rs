//! Local controls for a single projection. No additional hit boxes or
//! retained textures. System contrast uses the native pair.
use super::*;
pub(super) fn radius(f: &PanelFrame) -> i32 {
    dp(f.dpi, Palette::surface_style(f, f.style.dark).radius)
}

pub(super) fn thumb(out: &mut Paint<'_>, f: &PanelFrame, c: Palette, r: Rect) {
    let color = fade(c.ink, 95 + u32::from(f.heat) / 3);
    round(out, r, h(r).min(w(r)) / 2, color);
}
