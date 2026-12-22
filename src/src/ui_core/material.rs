//! One physical, rounded surface. The host resolves local style and supplies
//! an optional, already filtered background. The renderer never captures one.
use crate::Rect;

mod cpu;
mod filter;
mod texture;

pub use crate::Contour;
pub use cpu::{Background, Cpu, ring, round, tint_row};
pub use filter::{Fog, dissolve};
pub use texture::Texture;

#[derive(Clone, Copy, Debug)]
pub struct Shadow {
    pub spread: i32,
    pub opacity: u8,
    /// A lifted surface casts a darker shadow below the contour.
    pub lifted: bool,
}

/// Opaque sRGB stops, with the user's opacity applied after interpolation.
#[derive(Clone, Copy, Debug)]
pub struct Tint {
    pub top: u32,
    pub bottom: u32,
    pub opacity: u8,
    pub ease_out: bool,
    /// Optional colour wash above a physical y coordinate.
    pub wash: Option<Wash>,
}

#[derive(Clone, Copy, Debug)]
pub struct Wash {
    pub bottom: i32,
    pub color: u32,
    pub weight: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct Blur {
    /// Contribution of the filtered background, in 256ths.
    pub weight: u16,
    /// Tint opacity only when a background is actually bound.
    pub tint_opacity: u8,
}

/// Premultiplied ARGB. The bevel affects the tint, never the artwork.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub width: i32,
    pub color: u32,
    pub bevel: Option<Bevel>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Bevel {
    pub width: i32,
    pub key: u32,
    pub shade: u32,
    pub dark: bool,
    pub diffuse: bool,
    /// Intensity of the narrow return highlight inside a polished edge.
    pub caustic: u8,
    pub transmission: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub contour: Contour,
    pub shadow: Option<Shadow>,
    pub blur: Option<Blur>,
    pub tint: Tint,
    pub edge: Edge,
}

impl Surface {
    /// Same envelope for drawing, erasing a previous pose and restacking.
    pub fn footprint(&self) -> Rect {
        let r = self.contour.bounds;
        let pad = self.shadow.map_or(0, |s| s.spread);
        Rect {
            left: r.left - pad,
            top: r.top - pad,
            right: r.right + pad,
            bottom: r.bottom + pad,
        }
    }

    /// Changes in the *filtered* source affect the face, not its shadow.
    pub fn filter_bounds(&self) -> Option<Rect> {
        self.blur.map(|_| self.contour.bounds)
    }

    pub fn clip(&self, damage: Rect) -> Option<Patch<'_>> {
        let r = self.contour.bounds;
        if r.left >= r.right || r.top >= r.bottom {
            return None;
        }
        let area = damage.intersection(self.footprint())?;
        Some(Patch {
            surface: self,
            area,
            face: area.intersection(r),
        })
    }
}

pub struct Patch<'s> {
    surface: &'s Surface,
    area: Rect,
    /// None for shadow-only damage. No foreground or filter work is needed.
    pub face: Option<Rect>,
}

/// A sharp, tightly packed premultiplied ARGB plane, in canvas coordinates.
/// Can be just the visible patch or an unchanged full-size cached layer.
#[derive(Clone, Copy)]
pub struct Foreground<'a> {
    pub bounds: Rect,
    pub pixels: &'a [u32],
}

/// Draw shadow outside the contour. Inside, combine the optional background,
/// tint and edge, then place the unfiltered foreground. Clip the result once.
#[derive(Clone, Copy)]
pub struct Draw<'a, B> {
    pub area: Rect,
    pub contour: Contour,
    pub shadow: Option<Shadow>,
    pub background: Option<(B, u16)>,
    pub tint: Tint,
    pub edge: Edge,
    pub foreground: Foreground<'a>,
}

impl<'a, B> Draw<'a, B> {
    /// Resolve a host source once per visible, filtered face. No lookup or
    /// allocation is needed for a shadow-only patch or an unfiltered surface.
    pub fn map_background<T>(self, resolve: impl FnOnce(B) -> T) -> Draw<'a, T> {
        Draw {
            area: self.area,
            contour: self.contour,
            shadow: self.shadow,
            background: self.background.map(|(b, weight)| (resolve(b), weight)),
            tint: self.tint,
            edge: self.edge,
            foreground: self.foreground,
        }
    }
}

pub trait Renderer<B> {
    fn draw_surface(&mut self, draw: Draw<'_, B>);
}

/// The immutable original behind a composite. Only a nonuniform image
/// needs a tightly packed premultiplied ARGB plane covering the target.
#[derive(Clone, Copy)]
pub enum Backdrop<'a> {
    Solid(u32),
    Pixels(&'a [u32]),
}

impl Backdrop<'_> {
    pub fn sample(self, index: usize) -> u32 {
        match self {
            Self::Solid(color) => color,
            Self::Pixels(pixels) => pixels[index],
        }
    }
}

/// Borrow the current composite and the immutable, original backdrop.
pub struct Target<'a> {
    pub bounds: Rect,
    pub pixels: &'a mut [u32],
    pub backdrop: Backdrop<'a>,
}

impl<'a> Target<'a> {
    pub fn cpu(self, scratch: &'a mut Vec<u64>) -> Cpu<'a> {
        Cpu {
            bounds: self.bounds,
            pixels: self.pixels,
            backdrop: self.backdrop,
            scratch,
        }
    }

    /// Read filtered light for a nonempty, in-bounds patch into tightly
    /// packed rows. Match the CPU's sampling phase, without applying the
    /// foreground or previous layers.
    pub fn read_light(
        &self,
        source: Background<'_>,
        area: Rect,
        out: &mut [u32],
        scratch: &mut Vec<u64>,
    ) {
        assert_eq!(self.bounds.intersection(area), Some(area));
        let width = (area.right - area.left) as usize;
        assert_eq!(out.len(), width * (area.bottom - area.top) as usize);
        for (y, row) in (area.top..area.bottom).zip(out.chunks_exact_mut(width)) {
            match source {
                Background::Fog(fog) => {
                    let v = (y - self.bounds.top) as usize;
                    for (x, dst) in (area.left..area.right).zip(row) {
                        *dst = fog.sample((x - self.bounds.left) as usize, v);
                    }
                }
                Background::Underlay { texture, .. } => {
                    let light = texture.row(y, area, scratch);
                    for (x, dst) in (area.left..area.right).zip(row) {
                        *dst = light.sample(x);
                    }
                }
            }
        }
        scratch.clear();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendError {
    Unavailable,
    Lost,
}

/// A per-canvas compositor. Complete writes within `draw.area` synchronously.
/// On error even a partial write is allowed: the host drops the backend and
/// replays the entire scene from its backdrop, not over the damaged target.
pub trait Backend {
    fn draw(
        &mut self,
        target: Target<'_>,
        draw: Draw<'_, Background<'_>>,
    ) -> Result<(), BackendError>;
}

impl Patch<'_> {
    pub fn draw<B>(
        self,
        renderer: &mut impl Renderer<B>,
        source: Option<B>,
        foreground: Foreground<'_>,
    ) {
        let Surface {
            mut contour,
            shadow,
            blur,
            mut tint,
            edge,
        } = *self.surface;
        let r = contour.bounds;
        contour.radius = contour
            .radius
            .clamp(0, (r.right - r.left).min(r.bottom - r.top) / 2);
        if let Some(face) = self.face {
            debug_assert_eq!(foreground.bounds.intersection(face), Some(face));
        }
        let background = self.face.and(blur).zip(source).map(|(filter, source)| {
            tint.opacity = filter.tint_opacity;
            (source, filter.weight)
        });
        renderer.draw_surface(Draw {
            area: self.area,
            contour,
            shadow,
            background,
            tint,
            edge,
            foreground,
        });
    }
}

#[test]
fn damage_can_cross_the_face_without_expanding_the_filtered_region() {
    let rect = |left, right| Rect {
        left,
        right,
        top: -4,
        bottom: 12,
    };
    let bounds = rect(-36, -10);
    let s = Surface {
        contour: Contour { bounds, radius: 6 },
        shadow: Some(Shadow {
            spread: 7,
            opacity: 50,
            lifted: true,
        }),
        blur: Some(Blur {
            weight: 256,
            tint_opacity: 160,
        }),
        tint: Tint {
            top: 0xffffffff,
            bottom: 0xffeeeeee,
            opacity: 190,
            ease_out: false,
            wash: None,
        },
        edge: Edge {
            width: 0,
            color: 0,
            bevel: None,
        },
    };
    assert_eq!(s.filter_bounds(), Some(bounds));
    let leading = s.clip(rect(-55, -28)).unwrap();
    assert_eq!(leading.area, rect(-43, -28));
    assert_eq!(leading.face, Some(rect(-36, -28)));
    assert_eq!(s.clip(rect(-10, 0)).unwrap().face, None);
    assert!(s.clip(rect(-3, 0)).is_none());
    let bare = Surface {
        shadow: None,
        blur: None,
        ..s
    };
    assert_eq!(bare.footprint(), bounds);
    assert!(bare.filter_bounds().is_none() && bare.clip(rect(-10, 0)).is_none());
}
