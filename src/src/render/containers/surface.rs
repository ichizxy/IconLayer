//! Premultiplied sRGB. Sample only immutable sources behind the artwork;
//! never feed the composite back into a subsequent frame.
use super::super::Wallpaper;
use super::{Canvas, Image, Paint, Rect, fade, intersection, over};
use ui_core::material::{Draw, Renderer, Tint};

mod optics;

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

pub(in crate::render) use super::super::mix;

pub(super) fn light(rgb: u32) -> bool {
    ((rgb >> 16) & 255) * 54 + ((rgb >> 8) & 255) * 183 + (rgb & 255) * 19 > 256 * 145
}

pub(super) fn tint_row(tint: Tint, bounds: Rect, y: i32) -> u32 {
    let mut t = ((y - bounds.top) * 256 / h(bounds)) as u32;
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

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    Preview,
    Live(&'a Wallpaper),
}

impl Renderer<Source<'_>> for Canvas {
    fn draw_surface(&mut self, draw: Draw<'_, Source<'_>>) {
        let Draw {
            area,
            contour,
            shadow,
            background,
            tint,
            edge,
            foreground,
        } = draw;
        let backdrop = &self.backdrop;
        let out = Paint {
            area: self.bounds,
            clip: area,
            data: self.dib.pixels(),
        };
        let (frame, fog, weight) = match background {
            Some((Source::Live(frame), weight)) => (Some(frame), None, u32::from(weight)),
            Some((Source::Preview, weight)) => {
                let sky = self
                    .preview
                    .as_mut()
                    .expect("preview source on a preview canvas");
                (
                    None,
                    Some(sky.frost(backdrop, w(out.area) as usize)),
                    u32::from(weight),
                )
            }
            None => (None, None, 0),
        };
        let r = contour.bounds;
        let radius = contour.radius;
        let stroke = edge.width;
        let blur = shadow.map_or(1, |s| s.spread.max(1)) as f32;
        let lifted = shadow.is_some_and(|s| s.lifted);
        let shadow = shadow.map_or(0, |s| s.opacity);
        let stride = w(foreground.bounds) as usize;
        let lens = optics::Bevel::new(contour, edge.bevel, out.area, backdrop);
        let band = stroke.max(lens.width);
        let rim = edge.color;
        let scratch = &mut self.containers.light_row;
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
                ((cast * t * t * t).round() as u32) << 24
            };
            // Under resolved text and artwork, only replace the original
            // wallpaper. A previous panel, icon or its shadow stays in place.
            let live = frame
                .filter(|_| depth >= 0)
                .map(|frame| frame.row(y, area, scratch));
            let illuminate = |x: i32, dst: u32| {
                let blurred = if let Some(row) = &live {
                    // Preserve the premultiplied foreground, including fractional
                    // icon and shadow coverage. Blank pixels carry hit-test alpha.
                    if dst == 0x01000000 {
                        row.sample(x)
                    } else if dst >> 24 == 255 {
                        return dst;
                    } else {
                        over(row.sample(x), dst)
                    }
                } else if let Some(fog) = fog {
                    let col = (x - out.area.left) as usize;
                    let row = (y - out.area.top) as usize;
                    if backdrop[row * w(out.area) as usize + col] != dst {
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
            let idx = ((y - out.area.top) * w(out.area) + area.left - out.area.left) as usize;
            let dst = &mut out.data[idx..idx + w(area) as usize];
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
                    if let Some(live) = &live
                        && weight == 256
                    {
                        live.composite(left, middle, &row[offset..], fill);
                    } else if weight != 0 {
                        for (x, (d, &p)) in (left..right).zip(middle.iter_mut().zip(&row[offset..]))
                        {
                            *d = over(illuminate(x, *d), over(fill, p));
                        }
                    } else {
                        for (d, &p) in middle.iter_mut().zip(&row[offset..]) {
                            let p = over(fill, p);
                            // On the input-only alpha of a blank desktop pixel,
                            // the remainder rounds to zero at source alpha >= 128.
                            *d = if *d == 0x01000000 && p >> 24 >= 128 {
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

pub(super) fn round(out: &mut Paint<'_>, r: Rect, radius: i32, fill: u32) {
    ring(out, r, radius, fill, 0, 0);
}

pub(super) fn ring(out: &mut Paint<'_>, r: Rect, radius: i32, fill: u32, edge: u32, width: i32) {
    let Some(clip) = intersection(out.clip, r) else {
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
            let mut out = Paint {
                area,
                clip,
                data: &mut data,
            };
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

pub(super) fn taps(position: i32, src: i32) -> (usize, usize, u32) {
    let n = position.clamp(0, (src - 1) * 256);
    (
        (n >> 8) as usize,
        ((n >> 8) + 1).min(src - 1) as usize,
        (n & 255) as u32,
    )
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
    let axis = |p: i32, src: i32, dst: i32| taps((p * 2 + 1) * src * 128 / dst - 128, src);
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
