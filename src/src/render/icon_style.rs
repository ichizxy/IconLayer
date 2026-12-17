//! Shared artwork layers. The caller retains its original cell geometry,
//! system highlight, keyboard focus, hit testing and image alpha.
use crate::pixels::Image;
use desktop_settings::icons::{Crop, Shape};
use std::borrow::Cow;

// Mask the source before interpolation and perspective projection. Keep the
// original texture, transparent pixels and sampling grid intact.
pub(crate) fn crop(
    image: &Image,
    shape: Shape,
    params: Crop,
    dpi: u32,
    size: i32,
) -> Cow<'_, Image> {
    let side = image.w.min(image.h);
    if shape == Shape::Original || side <= 0 || size <= 0 {
        return Cow::Borrowed(image);
    }
    let half = side as f32 * params.extent as f32 / 200.;
    let transformed = params.zoom != 100 || params.x != 0 || params.y != 0;
    let scale = 100. / params.zoom as f32;
    let offset = |n: i32| n as f32 * side as f32 / 100.;
    let r = match shape {
        Shape::Circle => half,
        Shape::Rounded => (params.radius as f32 * dpi as f32 / 96. * image.w.max(image.h) as f32
            / size as f32)
            .min(half),
        _ => 0.,
    };
    if !transformed && params.extent == 100 && r == 0. && image.w == image.h {
        return Cow::Borrowed(image);
    }
    let mut clipped = image.clone();
    for (y, row) in clipped.data.chunks_exact_mut(image.w as usize).enumerate() {
        let dy = (y as f32 + 0.5 - image.h as f32 * 0.5).abs() - half + r;
        if !transformed && params.extent == 100 && dy <= 0. && image.w <= side {
            continue;
        }
        for (x, p) in row.iter_mut().enumerate() {
            let dx = (x as f32 + 0.5 - image.w as f32 * 0.5).abs() - half + r;
            let distance = if dx > 0. && dy > 0. {
                (dx * dx + dy * dy).sqrt()
            } else {
                dx.max(dy)
            };
            let coverage = (r + 0.5 - distance).clamp(0., 1.);
            if coverage == 0. {
                *p = 0;
                continue;
            }
            if transformed {
                let source = |pos: usize, dim: i32, shift: i32| {
                    let middle = dim as f32 * 0.5;
                    (pos as f32 + 0.5 - middle - offset(shift)) * scale + middle
                };
                let u = source(x, image.w, params.x);
                let v = source(y, image.h, params.y);
                if u < 0. || v < 0. || u >= image.w as f32 || v >= image.h as f32 {
                    *p = 0;
                    continue;
                }
                *p = image.view().sample_linear(
                    (u * 256.).round() as i64 - 128,
                    (v * 256.).round() as i64 - 128,
                );
            }
            if coverage < 1. {
                *p = fade(*p, (coverage * 255.).round() as u32);
            }
        }
    }
    Cow::Owned(clipped)
}

#[test]
fn transform_before_mask() {
    let mut img = Image {
        w: 20,
        h: 20,
        data: vec![0; 400],
    };
    img.data[10 * 20 + 10] = 0xffffffff;
    let render = |c| crop(&img, Shape::Square, c, 96, 20);
    let shifted = render(Crop {
        x: 20,
        y: -10,
        ..Default::default()
    });
    assert_eq!(shifted.data[8 * 20 + 14], 0xffffffff);
    let small = render(Crop {
        x: 20,
        y: -10,
        extent: 30,
        ..Default::default()
    });
    assert!(small.data.iter().all(|c| *c == 0));
    let zoom = render(Crop {
        zoom: 200,
        ..Default::default()
    });
    assert!(zoom.data.iter().filter(|p| **p != 0).count() > 1);
    assert_eq!(img.data[210], 0xffffffff);
}
#[test]
fn crop_keeps_source_and_transparent_art() {
    let mut img = Image {
        w: 32,
        h: 32,
        data: vec![0xff113355; 1024],
    };
    img.data[16 * 32 + 16] = 0;
    let circle = crop(&img, Shape::Circle, Crop::default(), 96, 32);
    assert_eq!(circle.data[0], 0);
    assert_eq!(circle.data[16 * 32 + 16], 0);
    assert_eq!(circle.data[16 * 32 + 8], img.data[16 * 32 + 8]);
    assert!(circle.data.iter().any(|p| matches!(p >> 24, 1..=254)));
    assert_eq!(img.data[0], 0xff113355);
    assert_eq!(
        crop(&img, Shape::Rounded, Crop::default(), 96, 32).data[0],
        0
    );
    assert_eq!(
        crop(&img, Shape::Square, Crop::default(), 96, 32).data,
        img.data
    );
    assert_eq!(
        crop(&img, Shape::Original, Crop::default(), 96, 32).data,
        img.data
    );
}

use super::{Desktop, Paint, Rect, fade};
use desktop_settings::icons::{Check, Hover, Plate, Scope, Selected, Style};
use ui_core::material::ring;

pub(crate) fn item_scope(d: &Desktop, id: usize) -> Option<Scope> {
    let key = d.layout_items().get(id)?.key.as_ref()?;
    // Stable across reordering. Do not persist file names or Shell paths.
    let mut value = 0xcbf29ce484222325u64;
    for part in [&key.identity, &key.leaf] {
        for byte in (part.len() as u64).to_le_bytes().iter().chain(part) {
            value = (value ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }
    Some(Scope::Item(value))
}

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub icon: Rect,
    pub dpi: u32,
    pub accent: u32,
    pub hot: bool,
    pub selected: bool,
    pub alpha: u32,
}

impl Sample {
    fn dp(self, n: i32) -> i32 {
        ((n as i64 * self.dpi as i64 + 48) / 96) as i32
    }
    fn area(self, pad: i32) -> Rect {
        let r = self.icon;
        let d = self.dp(pad);
        Rect {
            left: r.left - d,
            top: r.top - d,
            right: r.right + d,
            bottom: r.bottom + d,
        }
    }
    /// Returns true when the owner should still draw its system highlight.
    pub fn draw(self, out: &mut Paint<'_>, s: Style) -> bool {
        let color = 0xff000000 | s.color.unwrap_or(self.accent);
        let radius = self.dp(s.radius.into());
        let alpha = (u32::from(s.opacity) * 255 + 50) / 100;
        let tint = |n| fade(color, self.alpha * n / 255);
        if s.plate != Plate::None {
            let r = self.area(3);
            let rad = match s.plate {
                Plate::Circle => r.right - r.left,
                Plate::Rounded => radius,
                _ => 0,
            };
            ring(out, r, rad, tint(alpha), 0, 0);
        }
        let r = self.area(6);
        if self.selected {
            if s.selected == Selected::System {
                return true;
            }
            let fill = if s.selected == Selected::Outline {
                0
            } else {
                tint(alpha)
            };
            let edge = if s.selected == Selected::Fill {
                0
            } else {
                tint(255)
            };
            ring(
                out,
                r,
                if s.plate == Plate::Circle {
                    r.right - r.left
                } else {
                    radius
                },
                fill,
                edge,
                if edge == 0 { 0 } else { self.dp(2).max(1) },
            );
        } else if self.hot {
            match s.hover {
                Hover::System => return true,
                Hover::Off => {}
                shape => ring(
                    out,
                    r,
                    if shape == Hover::Circle {
                        r.right - r.left
                    } else {
                        radius
                    },
                    tint(alpha),
                    0,
                    0,
                ),
            }
        }
        false
    }
}

pub(crate) fn checkbox(out: &mut Paint<'_>, r: Rect, checked: bool, shape: Check, accent: u32) {
    let n = r.right - r.left;
    let width = (n / 10).max(1);
    let color = 0xff000000 | accent;
    ring(
        out,
        r,
        if shape == Check::Circle { n / 2 } else { 0 },
        if checked { color } else { 0xffffffff },
        if checked { color } else { 0xff606060 },
        width,
    );
    if checked {
        let ink = if ((color >> 16) & 255) * 299 + ((color >> 8) & 255) * 587 + (color & 255) * 114
            > 150000
        {
            0xff111111
        } else {
            0xffffffff
        };
        for x in n / 5..n * 4 / 5 {
            let y = n * 6 / 10 - (x - n * 2 / 5).abs();
            for off in 0..width {
                out.dot(r.left + x, r.top + y + off, ink);
            }
        }
    }
}
