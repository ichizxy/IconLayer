//! Local controls for a single projection. No additional hit boxes or
//! retained textures. System contrast uses the native pair.
use super::*;
use surface::{mix, ring};
use ui_core::Family;

/// A stepped key: recessed socket, a lower lip and a separate contact face.
/// Lighting scales with the material; a fully transparent rail has no keys.
fn key(out: &mut Paint<'_>, r: Rect, depth: i32, c: Palette, alpha: u32, pressure: u32) -> i32 {
    if w(r).min(h(r)) < depth * 5 || alpha == 0 {
        return 0;
    }
    let rim = (depth / 2).max(1);
    let radius = (depth * 3).min(h(r) / 3);
    let ink = |color, amount| fade(color, amount * alpha / 255);
    let dark = if c.dark {
        ink(0xff100f0b, 128)
    } else {
        ink(0xff493e2c, 58)
    };
    let light = ink(0xfffffcf5, if c.dark { 36 } else { 174 });
    round(out, r, radius, dark);
    let mut face = inset(r, rim);
    let travel = (depth * pressure as i32 + 127) / 255;
    face.top += travel;
    face.bottom -= depth - travel;
    let body = mix(c.keycap(), c.accent, 76 * pressure / 255);
    ring(out, face, radius - rim, ink(body, 206), light, rim);
    travel
}

/// A recessed light pipe rides the key face. The same scale reads tab
/// engagement and the actual lens displacement, not time since hover.
fn meter(out: &mut Paint<'_>, r: Rect, dpi: u32, track: u32, light: u32, amount: u32) {
    let radius = dp(dpi, 1);
    let width = (w(r) / 2).min(dp(dpi, 36));
    let x = r.left + (w(r) - width) / 2;
    let y = r.bottom - dp(dpi, 6);
    let rail = rect(x, y, width, dp(dpi, 2));
    round(out, rail, radius, track);
    let fill = (width * amount as i32 + 127) / 255;
    if fill > 0 {
        round(
            out,
            rect(x + (width - fill) / 2, y, fill, h(rail)),
            radius,
            light,
        );
    }
}

pub(super) fn metered_tab(f: &PanelFrame) -> bool {
    // Use the configured height rather than a transitional tab rectangle:
    // changing from a light pipe to a side LED would jump the title mid-fold.
    f.style.header == Header::Pill && f.style.header_height >= 33 && f.style.transparency != 100
}

pub(super) fn tabs(out: &mut Paint<'_>, f: &PanelFrame, c: Palette, alpha: u32, r: Rect) {
    let d = |n| dp(f.dpi, n).max(1);
    let opacity = alpha * c.alpha / 255;
    let accent = fade(if c.alpha < 152 { c.ink } else { c.accent }, alpha);
    // The indicator visits the keys. Detents and bookmark notches remain
    // attached to each title instead of sweeping across its glyphs.
    let pressure = |b: Rect| {
        let overlap = (r.right.min(b.right) - r.left.max(b.left)).max(0);
        (overlap * 255 / w(b).max(1)) as u32
    };
    let tabs = f.tabs.iter().chain(&f.paint.tabs);
    match f.design.family() {
        Family::Deck => {
            for b in tabs.map(|tab| tab.bounds) {
                let amount = pressure(b);
                let mut face = b;
                if f.style.header == Header::Pill {
                    face.bottom -= d(2) - key(out, b, d(2), c, opacity, amount);
                }
                if metered_tab(f) {
                    meter(out, face, f.dpi, fade(c.ink, opacity / 6), accent, amount);
                } else if w(b) >= d(78) {
                    let led = rect(b.left + d(9), b.top + (h(b) - d(6)) / 2, d(6), d(6));
                    round(out, led, d(3), fade(c.ink, opacity / 5));
                    round(out, led, d(3), fade(accent, amount));
                }
            }
            if f.style.header != Header::Pill {
                let channel = rect(r.left + d(5), r.bottom - d(2), w(r) - d(10), d(2));
                round(out, channel, d(1), accent);
            }
        }
        Family::Index => {
            let rail = rect(f.grip.left + d(10), r.bottom, w(f.grip) - d(20), 1);
            out.fill(rail, rule(c, opacity));
            if f.style.header == Header::Pill {
                let paper = if c.dark { 0xff1e433e } else { 0xffd9eee8 };
                round(out, r, d(4), fade(mix(paper, c.accent, 28), opacity / 2));
            }
            // A single moving rule connects the active leaf to its contents.
            let foot = rect(r.left + d(3), r.bottom - d(2), w(r) - d(6), d(2));
            out.fill(foot, accent);
            for b in tabs.map(|tab| tab.bounds) {
                let height = d(18).min(h(b) - d(5)) * pressure(b) as i32 / 255;
                if height > 0 && w(b) > d(48) {
                    bookmark(out, b.left + d(6), b.top, d(9), height, accent);
                }
            }
        }
        Family::Island => {}
    }
}

fn rule(c: Palette, opacity: u32) -> u32 {
    let ink = if c.dark { 0xffabbfc3 } else { 0xff264c51 };
    fade(ink, opacity * 86 / 255)
}

pub(super) fn bookmark(out: &mut Paint<'_>, x: i32, y: i32, width: i32, height: i32, ink: u32) {
    // Keep one connected flag even during the first few pixels of a turn.
    let tail = (width / 2).min(height / 3);
    out.fill(rect(x, y, width, height - tail), ink);
    for i in 0..tail {
        let dy = y + height - 1 - i;
        out.fill(rect(x, dy, i + 1, 1), ink);
        out.fill(rect(x + width - i - 1, dy, i + 1, 1), ink);
    }
}

pub(super) fn radius(f: &PanelFrame) -> i32 {
    dp(f.dpi, Palette::surface_style(f).radius)
}

/// Draw only on the existing cell and its assigned gap. Separators are
/// panel geometry, not attached to individual texture dirty rectangles.
pub(super) fn grid(out: &mut Paint<'_>, f: &PanelFrame, c: Palette) {
    if f.design.family() != Family::Index || c.high.is_some() || f.collapsed {
        return;
    }
    let line = rule(c, c.alpha);
    let gap = dp(f.dpi, f.style.gap) / 2;
    if gap == 0 {
        return;
    }
    let r = f.content;
    let horizontal = f.style.layout == Layout::Dock && !f.style.edge.vertical();
    let mut last = None;
    for slot in &f.slots {
        let b = slot.bounds;
        let pos = if horizontal { b.left } else { b.top };
        if last.replace(pos).is_none_or(|v| v == pos) {
            continue;
        }
        if horizontal {
            out.fill(rect(pos - gap, r.top + h(r) / 8, 1, h(r) * 3 / 4), line);
        } else {
            out.fill(rect(r.left, pos - gap, w(r), 1), line);
        }
    }
}

pub(super) fn cell(
    out: &mut Paint<'_>,
    f: &PanelFrame,
    c: Palette,
    slot: &Slot,
    alpha: u32,
    active: bool,
) -> (Rect, Option<Rect>) {
    let (mut icon, mut label) = (slot.icon, slot.label);
    if c.high.is_some() || c.alpha == 0 {
        return (icon, label);
    }
    let r = slot.bounds;
    let d = |n| dp(f.dpi, n).max(1);
    let opacity = c.alpha * alpha / 255;
    match f.design.family() {
        Family::Deck => {
            let face = if f.style.gap == 0 { inset(r, d(1)) } else { r };
            let nominal = d(f.style.icon_size);
            let gain = nominal * f.style.zoom / 100;
            let rise = (w(slot.icon) - nominal).clamp(0, gain);
            let level = (rise * 255 / gain.max(1)) as u32;
            let pressure = if active && (gain == 0 || f.hot != Some(Part::Item(slot.id))) {
                255
            } else {
                level
            };
            let depth = if f.style.labels { d(1) } else { d(2) };
            let travel = key(out, face, depth, c, opacity, pressure);
            // The Dock's logical icon spans the entire key. Keep one fixed
            // inset through zoom so even a full-bleed thumbnail clears the
            // socket, without changing the lens travel or the Shell key.
            if f.style.layout == Layout::Dock {
                // Round the combined inset once. A one-pixel increase in
                // size must never cost a pixel on *both* sides.
                let gap = (2 * d(4))
                    .min(2 * nominal / 9)
                    .min(w(icon).min(h(icon)) / 4)
                    .max(0);
                let pad = gap / 2;
                let lift = (depth - travel).min(pad);
                icon = rect(
                    icon.left + pad,
                    icon.top + pad - lift,
                    w(icon) - gap,
                    h(icon) - gap,
                );
                let mut cap = face;
                cap.bottom -= depth - travel;
                if !f.style.labels && gain > 0 && cap.bottom - icon.bottom >= d(7) && w(cap) > d(18)
                {
                    meter(
                        out,
                        cap,
                        f.dpi,
                        fade(c.ink, opacity / 6),
                        fade(c.accent, opacity),
                        level,
                    );
                }
            }
            if let Some(line) = &mut label
                && f.style.layout != Layout::List
            {
                // Borrow from the *gap*, never the line box. Fold/peek and
                // large zoom may already have consumed all of that space.
                let lift = (d(3) - travel).min((line.top - icon.bottom).max(0));
                line.top -= lift;
                line.bottom -= lift;
            }
        }
        Family::Index if active => {
            let bar = if f.style.layout == Layout::Dock && !f.style.edge.vertical() {
                rect(r.left + d(3), r.bottom - d(2), w(r) - d(6), d(2))
            } else {
                rect(r.left, r.top + d(3), d(2), h(r) - d(6))
            };
            out.fill(bar, fade(c.accent, opacity));
        }
        _ => {}
    }
    (icon, label)
}

pub(super) fn thumb(out: &mut Paint<'_>, f: &PanelFrame, c: Palette, r: Rect) {
    let color = fade(c.ink, 95 + u32::from(f.heat) / 3);
    if f.design.family() == Family::Deck && c.high.is_none() && c.alpha != 0 {
        let vertical = h(r) > w(r);
        let mut track = r;
        if vertical {
            track.top = f.content.top;
            track.bottom = f.content.bottom;
        } else {
            track.left = f.content.left;
            track.right = f.content.right;
        }
        round(out, track, dp(f.dpi, 1), fade(c.ink, c.alpha / 6));
        round(out, inset(r, -dp(f.dpi, 1)), dp(f.dpi, 1), color);
        let (x, y) = (r.left + w(r) / 2, r.top + h(r) / 2);
        let mark = if vertical {
            rect(r.left, y, w(r), 1)
        } else {
            rect(x, r.top, 1, h(r))
        };
        out.fill(mark, fade(0xffffffff, c.alpha));
    } else {
        round(out, r, h(r).min(w(r)) / 2, color);
    }
}
