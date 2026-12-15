//! The narrow rolled edge has two independent jobs: turn a key light
//! around a corner, and bend a transmission ray toward the pane's centre.
//! The latter never reads a neighbouring *output* pixel: a one-pixel
//! damage strip must have precisely the same source as the full frame.
use super::*;
use crate::material::{self, Contour};

fn normal(r: Rect, radius: i32, x: i32, y: i32) -> (f32, f32) {
    let l = x - r.left;
    let t = y - r.top;
    let right = r.right - 1 - x;
    let bottom = r.bottom - 1 - y;
    let dx = (radius - l.min(right)) as f32 - 0.5;
    let dy = (radius - t.min(bottom)) as f32 - 0.5;
    let sx = if l < right { -1. } else { 1. };
    let sy = if t < bottom { -1. } else { 1. };
    if dx > 0. && dy > 0. {
        let scale = (dx * dx + dy * dy).sqrt().recip();
        (dx * sx * scale, dy * sy * scale)
    } else if dx > dy {
        (sx, 0.)
    } else {
        (0., sy)
    }
}

// The four flats reuse the same one-dimensional profile, including the
// displaced texel pair. Only the small quarter circles need the full solve.
const MAX_BAND: usize = 32;
#[derive(Clone, Copy, Default)]
struct Response {
    rim: u32,
    depth: u32,
    bounce: u32,
}

#[derive(Clone, Copy, Default)]
struct Slice {
    faces: [Response; 4],
    inward: i32,
    fraction: u32,
}

pub(super) struct Bevel<'a> {
    pub width: i32,
    area: Rect,
    back: &'a [u32],
    key: u32,
    shade: u32,
    dark: bool,
    diffuse: bool,
    caustic: f32,
    transmission: u32,
    flat: [Slice; MAX_BAND],
}

impl<'a> Bevel<'a> {
    pub fn new(
        contour: Contour,
        bevel: Option<material::Bevel>,
        area: Rect,
        back: &'a [u32],
    ) -> Self {
        let r = contour.bounds;
        let bevel = bevel.unwrap_or_default();
        let width = bevel
            .width
            .min(w(r).min(h(r)) / 2)
            .clamp(0, MAX_BAND as i32);
        let mut lens = Self {
            width,
            area,
            back,
            key: bevel.key,
            shade: bevel.shade,
            dark: bevel.dark,
            diffuse: bevel.diffuse,
            caustic: f32::from(bevel.caustic),
            transmission: if back.first().is_some_and(|p| p >> 24 == 255) {
                u32::from(bevel.transmission)
            } else {
                0
            },
            flat: [Slice::default(); MAX_BAND],
        };
        for i in 0..width as usize {
            let roll = 1. - (i as f32 + 0.5) / width as f32;
            let bend = lens.bend(roll);
            lens.flat[i] = Slice {
                faces: [0.56, -0.56, 0.829, -0.829].map(|light| lens.response(roll, light)),
                inward: bend as i32,
                fraction: (bend.fract() * 256.).round() as u32,
            };
        }
        lens
    }

    // Inward displacement for a convex lip, index of refraction 1.5.
    // sin(i) falls quadratically towards the flat. Snell gives sin(r);
    // tan(i-r) times optical thickness gives the lateral travel in pixels.
    fn bend(&self, roll: f32) -> f32 {
        let i = roll * roll;
        let j = i * (1. / 1.5);
        let a = (1. - i * i).sqrt();
        let b = (1. - j * j).sqrt();
        self.width as f32 * 1.65 * (i * b - j * a) / (a * b + i * j)
    }

    fn refract(&self, at: (i32, i32), n: (f32, f32), roll: f32, dst: u32) -> u32 {
        let r = self.area;
        let x = at.0 - r.left;
        let y = at.1 - r.top;
        let stride = w(r) as usize;
        if dst >> 24 != 255 || self.back[y as usize * stride + x as usize] != dst {
            // An earlier layer or its shadow sits above the
            // backdrop. Leave that composited pixel intact under the glass.
            return dst;
        }
        let bend = self.bend(roll);
        let axis = |pos: i32, normal: f32, len: i32| {
            let v = (pos as f32 - bend * normal).clamp(0., (len - 1) as f32);
            let lo = v as i32;
            (
                lo as usize,
                (lo + 1).min(len - 1) as usize,
                ((v - lo as f32) * 256.) as u32,
            )
        };
        let (l, right, u) = axis(x, n.0, w(r));
        let (top, bottom, v) = axis(y, n.1, h(r));
        let row = |j: usize| mix(self.back[j * stride + l], self.back[j * stride + right], u);
        mix(dst, mix(row(top), row(bottom), v), self.transmission)
    }

    fn response(&self, roll: f32, light: f32) -> Response {
        // A white reflection from upper left, cool return light below it
        // and a thin dark meniscus between the reflection and the body.
        let spec = light * light * if light > 0. { 1. } else { 0.48 };
        if self.diffuse {
            return Response {
                rim: mix(
                    self.shade,
                    self.key,
                    ((if self.dark { 40. } else { 142. }) + 215. * spec + 50. * light)
                        .clamp(0., 256.) as u32,
                ),
                depth: (roll * roll * (12. - light * 9.)) as u32,
                bounce: (roll * roll * (if self.dark { 12. } else { 77. }) * (1. + light)) as u32,
            };
        }
        // Concentrate return light just inside the rim, strongest opposite
        // the key. Scale the profile with the bevel, not with the patch.
        let focus = self.caustic * roll.powi(6) * (0.6 - 0.4 * light);
        let bounce = roll * roll * (1. - light) * if self.dark { 26. } else { 58. };
        Response {
            rim: mix(
                self.shade,
                self.key,
                ((if self.dark { 38. } else { 122. }) + spec * 235.).min(256.) as u32,
            ),
            depth: (roll * roll * (45. + 28. * light + self.caustic * (1. - roll))) as u32,
            bounce: (bounce + focus).min(256.) as u32,
        }
    }

    #[inline]
    pub fn shade(
        &self,
        at: (i32, i32),
        contour: Contour,
        d: f32,
        stroke: i32,
        pixel: u32,
        dst: u32,
    ) -> (u32, u32) {
        let r = contour.bounds;
        let radius = contour.radius;
        let x = (at.0 - r.left).min(r.right - 1 - at.0);
        let y = (at.1 - r.top).min(r.bottom - 1 - at.1);
        if x >= radius || y >= radius {
            let k = x.min(y);
            let s = &self.flat[k as usize];
            let face = if x < y {
                usize::from(at.0 - r.left != x)
            } else {
                2 + usize::from(at.1 - r.top != y)
            };
            let film = s.faces[face];
            let color = if k < stroke {
                film.rim
            } else {
                mix(mix(pixel, self.shade, film.depth), self.key, film.bounce)
            };
            if self.transmission == 0 {
                return (color, dst);
            }
            let width = w(self.area);
            let px = at.0 - self.area.left;
            let py = at.1 - self.area.top;
            let pos = py * width + px;
            if self.back[pos as usize] != dst {
                return (color, dst);
            }
            let (step, room) = match face {
                0 => (1, width - 1 - px),
                1 => (-1, px),
                2 => (width, h(self.area) - 1 - py),
                _ => (-width, py),
            };
            let a = self.back[(pos + s.inward.min(room) * step) as usize];
            let b = self.back[(pos + (s.inward + 1).min(room) * step) as usize];
            let sample = mix(a, b, s.fraction);
            return (
                color,
                if self.transmission == 256 {
                    sample
                } else {
                    mix(dst, sample, self.transmission)
                },
            );
        }
        let n = normal(r, radius, at.0, at.1);
        let roll = (1. + d / self.width as f32).clamp(0., 1.);
        let film = self.response(roll, -0.56 * n.0 - 0.829 * n.1);
        let body = mix(mix(pixel, self.shade, film.depth), self.key, film.bounce);
        let color = if stroke > 0 {
            mix(film.rim, body, coverage(d + stroke as f32))
        } else {
            body
        };
        let behind = if self.transmission == 0 || roll == 0. {
            dst
        } else {
            self.refract(at, n, roll, dst)
        };
        (color, behind)
    }
}

#[test]
fn inward_ray_samples_only_the_owned_background() {
    let back: Vec<_> = (0..40 * 24).map(|i| 0xff000000 | ((i % 40) * 6)).collect();
    let lens = Bevel {
        width: 8,
        area: rect(-28, -9, 40, 24),
        back: &back,
        key: 0,
        shade: 0,
        dark: false,
        diffuse: false,
        caustic: 0.,
        transmission: 256,
        flat: [Slice::default(); MAX_BAND],
    };
    let x = -16;
    let dst = back[12];
    let refract = |roll, color| lens.refract((x, 0), (-1., 0.), roll, color);
    assert_eq!(refract(0., dst), dst);
    assert!(dst < refract(0.5, dst) && refract(0.5, dst) < refract(0.9, dst));
    assert_eq!(refract(0.9, 0xff00ffaa), 0xff00ffaa);
    assert_eq!(refract(0.9, 0x01000000), 0x01000000);
    let n = normal(rect(-20, -10, 35, 25), 8, -18, -8);
    assert!(n.0 < 0. && n.0 == n.1 && (n.0 * n.0 + n.1 * n.1 - 1.).abs() < 1e-5);
}
