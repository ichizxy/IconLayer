//! Premultiplied sRGB. Sample only immutable sources behind the artwork;
//! never feed the composite back into a subsequent frame.
use super::{Backdrop, Draw, Fog, Renderer, Texture, Tint};
use crate::Rect;
use crate::raster::{Paint, fade, mix, over};

mod optics;

#[cfg(test)]
mod tests;

fn w(r: Rect) -> i32 {
    r.right - r.left
}
fn h(r: Rect) -> i32 {
    r.bottom - r.top
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

/// Tint at a physical row inside the face, after opacity and color wash.
pub fn tint_row(tint: Tint, bounds: Rect, y: i32) -> u32 {
    let offset = i64::from(y) - i64::from(bounds.top);
    let height = i64::from(bounds.bottom) - i64::from(bounds.top);
    let mut t = (offset * 256 / height) as u32;
    if tint.ease_out {
        t = 256 - (256 - t) * (256 - t) / 256;
    }
    let mut fill = mix(tint.top, tint.bottom, t);
    if let Some(wash) = tint.wash
        && y < wash.bottom
    {
        fill = mix(fill, wash.color, wash.weight.into());
    }
    fade(fill, tint.opacity.into())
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

/// Two ways to illuminate the surface without blurring foreground artwork.
#[derive(Clone, Copy)]
pub enum Background<'a> {
    /// Replace only untouched pixels of the full-size, opaque backdrop.
    Fog(&'a Fog),
    /// Place a texture behind all existing layers, treating the host's
    /// clear pixel as transparent even when it carries a nonzero alpha.
    Underlay { texture: &'a Texture, clear: u32 },
}

/// Borrow a tightly packed target, its original backdrop and reusable row
/// storage. Both planes cover `bounds`. An underlay may cover a larger area
/// (e.g. the same full-size texture when rendering a damage strip).
pub struct Cpu<'a> {
    pub bounds: Rect,
    pub pixels: &'a mut [u32],
    pub backdrop: Backdrop<'a>,
    pub scratch: &'a mut Vec<u64>,
}

impl Renderer<Background<'_>> for Cpu<'_> {
    fn draw_surface(&mut self, draw: Draw<'_, Background<'_>>) {
        let Draw {
            area,
            contour,
            shadow,
            background,
            tint,
            edge,
            foreground,
        } = draw;
        let bounds = self.bounds;
        let Some(area) = area.intersection(bounds) else {
            return;
        };
        let backdrop = self.backdrop;
        let pixels = &mut *self.pixels;
        assert_eq!(pixels.len(), w(bounds) as usize * h(bounds) as usize);
        // A uniform backdrop never changes under displacement. Skip the
        // refraction samples, but keep the bevel lighting and tint.
        let refract = match backdrop {
            Backdrop::Solid(_) => &[][..],
            Backdrop::Pixels(plane) => {
                assert_eq!(pixels.len(), plane.len());
                plane
            }
        };
        let (frame, fog, weight) = match background {
            Some((Background::Underlay { texture, clear }, weight)) => {
                assert_eq!(texture.bounds().intersection(area), Some(area));
                (Some((texture, clear)), None, u32::from(weight))
            }
            Some((Background::Fog(fog), weight)) => (None, Some(fog), u32::from(weight)),
            None => (None, None, 0),
        };
        let r = contour.bounds;
        let radius = contour.radius;
        let stroke = edge.width;
        let blur = shadow.map_or(1, |s| s.spread.max(1)) as f32;
        let lifted = shadow.is_some_and(|s| s.lifted);
        let shadow = shadow.map_or(0, |s| s.opacity);
        let stride = w(foreground.bounds) as usize;
        let lens = optics::Bevel::new(contour, edge.bevel, bounds, refract);
        let band = stroke.max(lens.width);
        let rim = edge.color;
        let scratch = &mut *self.scratch;
        for y in area.top..area.bottom {
            let depth = (y - r.top).min(r.bottom - 1 - y);
            let dy = (radius - depth) as f32 - 0.5;
            let v = ((y - r.top) as f32 / h(r) as f32).clamp(0., 1.);
            let bias = if lifted {
                1.72 - 0.85 * v
            } else {
                1.12 - 0.24 * v
            };
            let cast = if lifted {
                shadow as f32 * (0.51 + 0.55 * v)
            } else {
                shadow as f32
            };
            let shade = |d: f32| {
                let t = (1. - bias * d.max(0.) / blur).max(0.);
                // Lift can amplify the cast beyond opaque near the bottom edge.
                ((cast * t * t * t).round() as u32).min(255) << 24
            };
            // Under resolved text and artwork, only replace the original
            // backdrop. A previous layer or its shadow stays in place.
            let live = frame
                .filter(|_| depth >= 0)
                .map(|(frame, clear)| (frame.row(y, area, scratch), clear));
            let illuminate = |x: i32, dst: u32| {
                let blurred = if let Some((row, clear)) = &live {
                    // Preserve earlier layers, including fractional coverage.
                    if dst == *clear {
                        row.sample(x)
                    } else if dst >> 24 == 255 {
                        return dst;
                    } else {
                        over(row.sample(x), dst)
                    }
                } else if let Some(fog) = fog {
                    let col = (x - bounds.left) as usize;
                    let row = (y - bounds.top) as usize;
                    if backdrop.sample(row * w(bounds) as usize + col) != dst {
                        return dst;
                    }
                    fog.sample(col, row)
                } else {
                    return dst;
                };
                if weight == 256 {
                    blurred
                } else {
                    mix(dst, blurred, weight)
                }
            };
            let idx =
                (y - bounds.top) as usize * w(bounds) as usize + (area.left - bounds.left) as usize;
            let dst = &mut pixels[idx..idx + w(area) as usize];
            let fill = if depth >= 0 { tint_row(tint, r, y) } else { 0 };
            let row = if depth >= 0 && stride != 0 {
                let off = (y - foreground.bounds.top) as usize * stride;
                &foreground.pixels[off..off + stride]
            } else {
                &[]
            };
            // The straight shadow is constant across a scanline. The interior
            // needs compositing only. Leave the bevel and corners to the SDF.
            let skip = if depth < 0 {
                radius
            } else if depth < band {
                w(r)
            } else if dy > 0. {
                radius.max(band)
            } else {
                band
            };
            let left = (r.left + skip).clamp(area.left, area.right);
            let right = (r.right - skip).clamp(left, area.right);
            if left < right {
                let middle = &mut dst[(left - area.left) as usize..(right - area.left) as usize];
                if depth < 0 {
                    let color = shade(dy - radius as f32);
                    if color != 0 {
                        for d in middle {
                            *d = over(*d, color);
                        }
                    }
                } else {
                    let offset = (left - foreground.bounds.left) as usize;
                    if let Some((live, clear)) = &live
                        && weight == 256
                    {
                        live.composite(left, middle, &row[offset..], fill, *clear);
                    } else if weight != 0 {
                        for (x, (d, &p)) in (left..right).zip(middle.iter_mut().zip(&row[offset..]))
                        {
                            *d = over(illuminate(x, *d), over(fill, p));
                        }
                    } else {
                        for (d, &p) in middle.iter_mut().zip(&row[offset..]) {
                            let p = over(fill, p);
                            // At destination alpha 0 or 1 all premultiplied
                            // channels round to zero under a source alpha >= 128.
                            *d = if *d >> 24 <= 1 && p >> 24 >= 128 {
                                p
                            } else {
                                over(*d, p)
                            };
                        }
                    }
                }
            }
            for x in (area.left..left).chain(right..area.right) {
                let dst = &mut dst[(x - area.left) as usize];
                let d = distance(x, r, radius, dy);
                if d >= 0.5 {
                    if shadow > 0 {
                        *dst = over(*dst, shade(d));
                    }
                    continue;
                }
                let inside = coverage(d);
                let mut src = if inside < 256 { shade(d) } else { 0 };
                if inside > 0 {
                    let p = row[(x - foreground.bounds.left) as usize];
                    if weight != 0 {
                        let back = illuminate(x, *dst);
                        *dst = if inside == 256 {
                            back
                        } else {
                            mix(*dst, back, inside)
                        };
                    }
                    let body = if lens.width > 0 && -d < lens.width as f32 {
                        let (color, behind) = lens.shade((x, y), contour, d, stroke, fill, *dst);
                        *dst = if inside == 256 {
                            behind
                        } else {
                            mix(*dst, behind, inside)
                        };
                        color
                    } else if stroke > 0 {
                        mix(rim, fill, coverage(d + stroke as f32))
                    } else {
                        fill
                    };
                    let body = over(body, p);
                    src = if inside == 256 {
                        body
                    } else {
                        mix(src, body, inside)
                    };
                }
                *dst = over(*dst, src);
            }
        }
        scratch.clear();
    }
}

/// Fill a rounded rectangle using the same pixel coverage as a surface.
pub fn round(out: &mut Paint<'_>, r: Rect, radius: i32, fill: u32) {
    ring(out, r, radius, fill, 0, 0);
}

/// Paint an antialiased fill and an inset stroke in a single pass.
pub fn ring(out: &mut Paint<'_>, r: Rect, radius: i32, fill: u32, edge: u32, width: i32) {
    let Some(clip) = out.clip().intersection(r) else {
        return;
    };
    let radius = radius.min(w(r).min(h(r)) / 2).max(0);
    for y in clip.top..clip.bottom {
        let depth = (y - r.top).min(r.bottom - 1 - y);
        let dy = (radius - depth) as f32 - 0.5;
        let border = depth < width;
        // Large transfers can be almost circular. Solve the two scanline
        // intersections once; leave the fractional fringe to the exact SDF.
        let (outside, skip) = if dy > 0. {
            let span = |r: f32| (r * r - dy * dy).sqrt() as i32;
            let inner = if border { radius } else { radius - width };
            (
                (radius - 1 - span(radius as f32 + 0.5)).max(0),
                radius - span(inner as f32 - 0.5),
            )
        } else {
            (0, width)
        };
        let start = clip.left.max(r.left + outside);
        let end = clip.right.min(r.right - outside);
        if start >= end {
            continue;
        }
        let left = (r.left + skip).clamp(start, end);
        let right = (r.right - skip).clamp(left, end);
        if left < right {
            let color = if border { edge } else { fill };
            if color != 0 {
                out.fill(rect(left, y, right - left, 1), color);
            }
        }
        for x in (start..left).chain(right..end) {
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

#[test]
fn clipped_transfer_spans_match_per_pixel_coverage() {
    let (base, fill, edge) = (0x7f621806, 0x80316273, 0xc3305624);
    for (w, h, radius, width) in [(448, 320, 157, 2), (81, 81, 40, 0), (24, 17, 2, 3)] {
        let area = rect(-48, 27, w, h);
        for clip in [area, rect(area.left + w / 5, area.top, 1, h)] {
            let mut data = vec![base; (w * h) as usize];
            let mut out = Paint::new(area, clip, &mut data);
            ring(&mut out, area, radius, fill, edge, width);
            for y in 0..h {
                let dy = (radius - y.min(h - 1 - y)) as f32 - 0.5;
                for x in 0..w {
                    let px = area.left + x;
                    let expected = if (clip.left..clip.right).contains(&px) {
                        let d = distance(px, area, radius, dy);
                        let color = if width == 0 {
                            fill
                        } else {
                            mix(edge, fill, coverage(d + width as f32))
                        };
                        over(base, mix(0, color, coverage(d)))
                    } else {
                        base
                    };
                    assert_eq!(data[(y * w + x) as usize], expected, "{radius}: {x}, {y}");
                }
            }
        }
    }
}
