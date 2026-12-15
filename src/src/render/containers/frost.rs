//! Cast light on the projected geometry. Inputs are instantaneous physical
//! footprints, including spring reversals; the painter owns no animation.
use super::*;
use surface::{mix, ring};

pub(super) struct Face {
    bounds: Rect,
    left: bool,
    depth: f32,
    strength: u32,
}

/// Artwork is stored old viewport first, then the new one. Pair by visible
/// cell, not file index. Different scroll offsets can still share a hinge.
pub(super) fn turn(panel: &PanelFrame, index: usize) -> Option<Face> {
    let left_tab = panel.paint.turn_left?;
    let count = panel.paint.slots.len();
    let cell = if index < count { index } else { index - count };
    let old = panel.paint.slots.get(cell)?;
    let new = panel.slots.get(cell)?;
    if old.bounds != new.bounds || old.alpha == 0 || new.alpha == 0 {
        return None;
    }
    let (a, b) = if old.tab == left_tab {
        (old, new)
    } else {
        (new, old)
    };
    // Canonical order makes even a mid-zoom reversal pixel-identical.
    let strength = u32::from(a.alpha) + u32::from(b.alpha);
    let t = f64::from(a.alpha) / f64::from(strength);
    let mut bounds = b.icon.interpolate(a.icon, t);
    let seam = bounds.left + (f64::from(w(bounds)) * t).round() as i32;
    let left = (index < count) == (old.tab == left_tab);
    if left {
        bounds.right = seam;
    } else {
        bounds.left = seam;
    }
    Some(Face {
        bounds,
        left,
        depth: 0.30 * if left { 1. - t } else { t } as f32,
        strength: strength.min(255),
    })
}

impl Face {
    /// Project one trapezoid, full height at the shared edge. Both texture
    /// axes use the same perspective division. Never sample the other face.
    pub(super) fn draw(self, out: &mut Paint<'_>, image: &Image, opacity: u32) {
        let r = self.bounds;
        let Some(clip) = intersection(out.clip, r) else {
            return;
        };
        let size = image.w.max(image.h) as f32;
        let opacity = opacity * self.strength / 255;
        // Shell cutouts have transparent gutters. Roll those behind the
        // hinge instead of squeezing two detached silhouettes side by side.
        // A full-bleed photograph uses the entire plane.
        let edge = if self.left { image.w - 1 } else { 0 } as usize;
        let cutout = image
            .data
            .chunks_exact(image.w as usize)
            .all(|row| row[edge] >> 24 == 0);
        let crop = if cutout { self.depth * 3. } else { 0. };
        for x in clip.left..clip.right {
            let u = ((x - r.left) as f32 + 0.5) / w(r) as f32;
            let away = if self.left { 1. - u } else { u };
            let height = 1. - away * self.depth;
            let s = crop + (1. - crop) * away * (1. - self.depth) / height;
            let sx = (if self.left { 0.5 - s } else { s - 0.5 }) * size + image.w as f32 * 0.5;
            if sx < 0. || sx >= image.w as f32 {
                continue;
            }
            let (l, right, tx) = surface::taps((sx * 256.) as i32 - 128, image.w);
            let scale = h(r) as f32 * height / size;
            let top = (h(r) as f32 - image.h as f32 * scale) * 0.5;
            let shade = (self.depth * (65. + away * 112.)) as u32;
            for y in clip.top..clip.bottom {
                let v = y - r.top;
                let edge = (v + 1).min(h(r) - v) as f32 - top;
                if edge <= 0. {
                    continue;
                }
                let sy = (v as f32 + 0.5 - top) / scale;
                let (a, b, ty) = surface::taps((sy * 256.) as i32 - 128, image.h);
                let row = |i| {
                    let row = &image.data[i * image.w as usize..];
                    mix(row[l], row[right], tx)
                };
                let pixel = mix(row(a), row(b), ty);
                if pixel != 0 {
                    let lit = mix(pixel, pixel & 0xff000000, shade);
                    out.dot(x, y, fade(lit, (opacity as f32 * edge.min(1.)) as u32));
                }
            }
        }
    }
}

/// A thin translucent face. The lower rim turns away from the key light.
/// Interpolate each scanline relative to the entire face, not the damage.
fn face(out: &mut Paint<'_>, r: Rect, radius: i32, c: Palette, opacity: u32, width: i32) {
    let Some(area) = intersection(out.clip, r).filter(|_| opacity != 0) else {
        return;
    };
    let clip = out.clip;
    let (top, base, light, edge) = if c.dark {
        (0xff476875, 0xff183c49, 0xffacdbe2, 0xff001422)
    } else {
        (0xffffffff, 0xffdbf0f4, 0xffffffff, 0xff66929e)
    };
    let base = mix(base, c.accent, if c.dark { 16 } else { 10 });
    for y in area.top..area.bottom {
        let t = ((y - r.top) * 256 / (h(r) - 1).max(1)) as u32;
        let body = fade(mix(top, base, t), opacity);
        let rim = fade(
            mix(light, edge, t * t / 256),
            (opacity + opacity / 3).min(255),
        );
        out.clip.top = y;
        out.clip.bottom = y + 1;
        ring(out, r, radius, body, rim, width);
    }
    out.clip = clip;
}

pub(super) fn indicator(out: &mut Paint<'_>, f: &PanelFrame, c: Palette, r: Rect, alpha: u32) {
    let tabs = f.tabs.iter().chain(&f.paint.tabs);
    let rail = tabs
        .map(|t| t.bounds)
        .reduce(super::super::enclosing)
        .unwrap_or(r);
    let line = dp(f.dpi, 1).max(1);
    let opacity = alpha * c.alpha / 255;
    let channel = if c.dark { 0xff031019 } else { 0xff31566b };
    ring(
        out,
        rail,
        h(rail) / 2,
        fade(channel, opacity / 8),
        fade(channel, opacity / 12),
        line,
    );
    let cap = inset(r, line);
    round(
        out,
        rect(cap.left, cap.top + line, w(cap), h(cap)),
        h(cap) / 2,
        fade(channel, opacity / 4),
    );
    face(out, cap, h(cap) / 2, c, opacity, line);
}

pub(super) fn lens(out: &mut Paint<'_>, f: &PanelFrame, c: Palette) {
    let Some((r, strength)) = f.paint.lens else {
        return;
    };
    let opacity = c.alpha * u32::from(strength) / 255;
    if opacity == 0 {
        return;
    }
    let line = dp(f.dpi, 1).max(1);
    let radius = w(r).min(h(r)) / 3;
    round(
        out,
        inset(r, -line),
        radius + line,
        fade(c.accent, opacity / 3),
    );
    face(out, r, radius, c, opacity * 4 / 5, line);
}

// Let the selection breathe below the baseline. It borrows only the
// assigned gap. Use the same footprint for clipping and the active ring.
pub(super) fn footprint(panel: &PanelFrame, slot: &Slot) -> Rect {
    let mut r = slot.bounds;
    if panel.style.layout == Layout::Dock && !panel.style.labels {
        return panel.lens_footprint(slot);
    }
    if panel.style.layout == Layout::Grid && slot.label.is_some() {
        r.bottom += dp(panel.dpi, 3).min(dp(panel.dpi, panel.style.gap) / 2);
    }
    r
}

pub(super) fn mark(
    out: &mut Paint<'_>,
    panel: &PanelFrame,
    colors: Palette,
    slot: &Slot,
    selected: bool,
    focus: bool,
    pressed: bool,
) {
    let r = footprint(panel, slot);
    let line = dp(panel.dpi, 1).max(1);
    let radius = if panel.style.layout == Layout::Dock && !panel.style.labels {
        // A pressed or selected cell takes over the same illuminated
        // silhouette when the moving lens centres over it.
        w(r).min(h(r)) / 3
    } else {
        design::radius(panel) + dp(panel.dpi, 4)
    };
    let strength = u32::from(slot.alpha);
    if !selected && !focus && !pressed {
        if panel.style.layout != Layout::Dock || panel.paint.lens.is_none() || colors.alpha == 0 {
            face(out, r, radius, colors, strength / 2, line);
        }
        return;
    }
    let pressure = if pressed {
        130
    } else if selected {
        60
    } else {
        18
    };
    let edge = if focus || pressed { 236 } else { 150 };
    ring(
        out,
        r,
        radius,
        fade(colors.accent, strength * pressure / 255),
        fade(colors.active_ink, strength * edge / 255),
        if focus { line * 2 } else { line },
    );
    if pressed || selected {
        let inner = inset(r, if focus { line * 2 } else { line });
        let reflection = if pressed { 0xff001b31 } else { 0xffffffff };
        ring(
            out,
            inner,
            radius - line,
            0,
            fade(reflection, strength / 3),
            line,
        );
    }
}
