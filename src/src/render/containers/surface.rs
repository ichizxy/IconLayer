//! All color is premultiplied sRGB. No sampling of the user's desktop:
//! glass gets its light from the top rim, mist from diffuse tint.
use super::*;

pub(super) fn dp(dpi: u32, n: i32) -> i32 {
    ((dpi as i64 * i64::from(n) + 48) / 96) as i32
}

pub(super) fn w(r: Rect) -> i32 {
    r.right - r.left
}
pub(super) fn h(r: Rect) -> i32 {
    r.bottom - r.top
}

pub(super) fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

pub(super) fn inset(r: Rect, d: i32) -> Rect {
    rect(r.left + d, r.top + d, w(r) - 2 * d, h(r) - 2 * d)
}

/// Blend pairs of channels without dropping a bit of coverage at the ends.
pub(super) fn mix(a: u32, b: u32, t: u32) -> u32 {
    let lerp = |x, y| {
        (((x & 0xff00ffu32) * (256 - t) + (y & 0xff00ffu32) * t + 0x800080u32) >> 8) & 0xff00ffu32
    };
    lerp(a, b) | lerp(a >> 8, b >> 8) << 8
}

pub(super) fn light(rgb: u32) -> bool {
    ((rgb >> 16) & 255) * 54 + ((rgb >> 8) & 255) * 183 + (rgb & 255) * 19 > 256 * 145
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    top: u32,
    bottom: u32,
    pub ink: u32,
    pub secondary: u32,
    pub accent: u32,
    pub active_ink: u32,
    pub alpha: u32,
    pub dark: bool,
    pub high: Option<Contrast>,
}

impl Palette {
    pub fn new(style: Style, high: Option<Contrast>) -> Self {
        let alpha = ((100 - style.transparency) as u32 * 255 + 50) / 100;
        if let Some(c) = high {
            return Self {
                top: c.window,
                bottom: c.window,
                ink: c.text,
                secondary: c.text,
                active_ink: c.highlight,
                dark: !light(c.window),
                accent: c.highlight,
                high,
                alpha,
            };
        }
        let tint = 0xff000000 | style.tint;
        let accent = 0xff000000 | style.accent;
        let (top, bottom) = match (style.material, style.dark) {
            (Material::Glass, false) => {
                let porcelain = if light(tint) {
                    tint
                } else {
                    mix(tint, 0xffffffff, 195)
                };
                (
                    mix(porcelain, 0xffffffff, 170),
                    mix(porcelain, 0xffc8d9ef, 40),
                )
            }
            (Material::Glass, true) => (mix(0xff282e3c, tint, 35), mix(0xff131823, tint, 6)),
            (Material::Mist, false) => {
                let fog = if light(tint) {
                    tint
                } else {
                    mix(tint, 0xfff6f6f4, 183)
                };
                (mix(fog, 0xfff6f6f4, 139), mix(fog, 0xffd6dae3, 122))
            }
            (Material::Mist, true) => (mix(0xff262934, tint, 15), mix(0xff1e202a, tint, 12)),
            (Material::Solid, false) => (tint, tint),
            (Material::Solid, true) => {
                let graphite = mix(0xff11131a, tint, 38);
                (graphite, graphite)
            }
        };
        let dark = !light(mix(top, bottom, 128));
        let ink = if dark || alpha < 152 {
            0xfffafdff
        } else {
            0xff182339
        };
        let secondary = if alpha < 152 {
            ink
        } else {
            mix(ink, bottom, 68)
        };
        let active_ink = if light(accent) == light(top) || dark {
            mix(accent, ink, 130)
        } else {
            mix(accent, ink, 44)
        };
        Self {
            top,
            bottom,
            ink,
            secondary,
            accent,
            active_ink,
            alpha,
            dark,
            high,
        }
    }

    // At low opacity use the desktop glyph rim against unknown wallpaper.
    pub fn text(self, color: u32) -> Option<u32> {
        (self.alpha >= 152 || self.high.is_some()).then_some(color)
    }
}

pub(super) fn penumbra(f: &PanelFrame) -> i32 {
    if f.style.transparency == 100 {
        0
    } else {
        dp(f.dpi, 15)
    }
}

pub(super) fn base(layer: &mut Paint<'_>, f: &PanelFrame, colors: Palette) {
    let r = layer.area;
    let classic = f.style.header == Header::Classic && !f.collapsed && colors.high.is_none();
    for (i, row) in layer.data.chunks_exact_mut(w(r) as usize).enumerate() {
        let y = r.top + i as i32;
        let t = ((y - f.bounds.top) * 256 / h(f.bounds)) as u32;
        let t = if f.style.material == Material::Glass {
            256 - (256 - t) * (256 - t) / 256
        } else {
            t
        };
        let mut fill = mix(colors.top, colors.bottom, t);
        if classic && y < f.grip.bottom {
            fill = mix(fill, colors.accent, if f.style.dark { 58 } else { 27 });
        }
        row.fill(fade(fill, colors.alpha));
    }
}

// Signed distance from a pixel centre to a rounded rectangle. The commonly
// visited straight portions don't need a square root.
fn distance(x: i32, r: Rect, radius: i32, dy: f32) -> f32 {
    let dx = (radius - (x - r.left).min(r.right - 1 - x)) as f32 - 0.5;
    if dx > 0. && dy > 0. {
        (dx * dx + dy * dy).sqrt() - radius as f32
    } else {
        dx.max(dy) - radius as f32
    }
}

fn coverage(d: f32) -> u32 {
    ((0.5 - d).clamp(0., 1.) * 256.).round() as u32
}

pub(super) fn composite(
    out: &mut Paint<'_>,
    layer: &Paint<'_>,
    area: Rect,
    f: &PanelFrame,
    c: Palette,
) {
    let r = f.bounds;
    let radius = f.radius.min(w(r).min(h(r)) / 2);
    let stroke = if c.alpha == 0 {
        0
    } else if c.high.is_some() {
        dp(f.dpi, 2)
    } else {
        dp(f.dpi, f.style.border)
    };
    let blur = penumbra(f).max(1) as f32;
    let shadow = if c.high.is_some() {
        0
    } else {
        c.alpha * (if c.dark { 76 } else { 47 }) / 255
    };
    let stride = w(layer.area) as usize;
    for y in area.top..area.bottom {
        let dy = (radius - (y - r.top).min(r.bottom - 1 - y)) as f32 - 0.5;
        let idx = ((y - out.area.top) * w(out.area) + area.left - out.area.left) as usize;
        let dst = &mut out.data[idx..idx + w(area) as usize];
        let row = if (r.top..r.bottom).contains(&y) {
            let off = (y - layer.area.top) as usize * stride;
            &layer.data[off..off + stride]
        } else {
            &[]
        };
        // Most samples lie on the interior scanline. Bypass edge math.
        let skip = if row.is_empty() || (y - r.top).min(r.bottom - 1 - y) < stroke {
            w(r)
        } else if dy > 0. {
            radius.max(stroke)
        } else {
            stroke
        };
        let left = (r.left + skip).clamp(area.left, area.right);
        let right = (r.right - skip).clamp(left, area.right);
        let rim = if let Some(high) = c.high {
            high.text
        } else {
            let t = ((y - r.top) * 256 / h(r)).clamp(0, 256) as u32;
            if f.style.material == Material::Glass {
                // A narrow reflected highlight, strongest on the upper lip.
                // Like the shadow it goes to zero with the material.
                let sheen = c.alpha * (255 - c.alpha) / 255;
                let rgb = if c.dark {
                    mix(0xff8995ac, 0xff404555, t)
                } else {
                    mix(0xffffffff, 0xffc3d3ed, t)
                };
                fade(rgb, c.alpha + sheen * (256 - t) / 256)
            } else {
                fade(mix(c.bottom, c.ink, 47), c.alpha)
            }
        };
        if left < right {
            let offset = (left - layer.area.left) as usize;
            let at = (left - area.left) as usize;
            for (d, &p) in dst[at..at + (right - left) as usize]
                .iter_mut()
                .zip(&row[offset..])
            {
                *d = over(*d, p);
            }
        }
        for x in (area.left..left).chain(right..area.right) {
            let d = distance(x, r, radius, dy);
            let inside = coverage(d);
            let mut src = 0;
            if inside != 256 && shadow > 0 {
                let bias = 1.12 - 0.24 * ((y - r.top) as f32 / h(r) as f32).clamp(0., 1.);
                let t = (1. - bias * d.max(0.) / blur).max(0.);
                src = ((shadow as f32 * t * t * t).round() as u32) << 24;
            }
            if inside > 0 {
                let p = row[(x - layer.area.left) as usize];
                let body = if stroke > 0 {
                    mix(rim, p, coverage(d + stroke as f32))
                } else {
                    p
                };
                src = mix(src, body, inside);
            }
            let dst = &mut dst[(x - area.left) as usize];
            *dst = over(*dst, src);
        }
    }
}

pub(super) fn round(out: &mut Paint<'_>, r: Rect, radius: i32, fill: u32) {
    ring(out, r, radius, fill, 0, 0);
}

pub(super) fn ring(out: &mut Paint<'_>, r: Rect, radius: i32, fill: u32, edge: u32, width: i32) {
    let Some(clip) = intersection(out.clip, r) else {
        return;
    };
    let radius = radius.min(w(r).min(h(r)) / 2).max(0);
    for y in clip.top..clip.bottom {
        let dy = (radius - (y - r.top).min(r.bottom - 1 - y)) as f32 - 0.5;
        let skip = if dy > 0. { radius.max(width) } else { width };
        let left = (r.left + skip).clamp(clip.left, clip.right);
        let right = (r.right - skip).clamp(left, clip.right);
        if left < right {
            let color = if (y - r.top).min(r.bottom - 1 - y) < width {
                edge
            } else {
                fill
            };
            if color != 0 {
                out.fill(rect(left, y, right - left, 1), color);
            }
        }
        for x in (clip.left..left).chain(right..clip.right) {
            let d = distance(x, r, radius, dy);
            let p = if width > 0 {
                mix(edge, fill, coverage(d + width as f32))
            } else {
                fill
            };
            out.dot(x, y, mix(0, p, coverage(d)));
        }
    }
}

// The Shell key remains at the maximum optical size. Resample its premultiplied
// channels about pixel centres instead of nearest-neighbour steps under the lens.
pub(super) fn icon(out: &mut Paint<'_>, image: &Image, r: Rect, alpha: u32) {
    let size = w(r).min(h(r));
    if size <= 0 {
        return;
    }
    let max = image.w.max(image.h);
    if size == max && w(r) == h(r) {
        out.icon(image, r, alpha);
        return;
    }
    let width = (image.w * size / max).max(1);
    let height = (image.h * size / max).max(1);
    let dest = rect(
        r.left + (w(r) - width) / 2,
        r.top + (h(r) - height) / 2,
        width,
        height,
    );
    let Some(clip) = intersection(out.clip, dest) else {
        return;
    };
    let axis = |p: i32, src: i32, dst: i32| {
        let n: i32 = ((p * 2 + 1) * src * 128 / dst - 128).clamp(0, (src - 1) * 256);
        (
            (n >> 8) as usize,
            ((n >> 8) + 1).min(src - 1) as usize,
            (n & 255) as u32,
        )
    };
    for y in clip.top..clip.bottom {
        let (a, b, t) = axis(y - dest.top, image.h, height);
        let upper = &image.data[a * image.w as usize..];
        let lower = &image.data[b * image.w as usize..];
        for x in clip.left..clip.right {
            let (l, r, u) = axis(x - dest.left, image.w, width);
            let p = mix(mix(upper[l], upper[r], u), mix(lower[l], lower[r], u), t);
            if p != 0 {
                out.dot(x, y, if alpha == 255 { p } else { fade(p, alpha) });
            }
        }
    }
}
