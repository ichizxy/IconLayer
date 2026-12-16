//! Resolve host-owned background caches only for patches that need light.
use super::super::{SurfaceDriver, Wallpaper};
use super::{Canvas, Rect};
use ui_core::material::{Background, Draw, Renderer, Target};

#[cfg(test)]
pub(super) use ui_core::material::tint_row;
pub(super) use ui_core::material::{ring, round};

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

pub(in crate::render) use ui_core::raster::mix;

pub(super) fn light(rgb: u32) -> bool {
    ((rgb >> 16) & 255) * 54 + ((rgb >> 8) & 255) * 183 + (rgb & 255) * 19 > 256 * 145
}

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    Preview,
    Live(&'a Wallpaper),
}

impl Renderer<Source<'_>> for Canvas {
    fn draw_surface(&mut self, draw: Draw<'_, Source<'_>>) {
        let bounds = self.bounds;
        let backdrop = &self.backdrop;
        let draw = draw.map_background(|source| match source {
            Source::Live(texture) => Background::Underlay {
                texture,
                // Transparent canvases reserve nonzero alpha for input.
                clear: backdrop[0],
            },
            Source::Preview => Background::Fog(
                self.preview
                    .as_mut()
                    .expect("preview source on a preview canvas")
                    .frost(backdrop, w(bounds) as usize),
            ),
        });
        let target = Target {
            bounds,
            pixels: self.dib.pixels(),
            backdrop,
        };
        match &mut self.surfaces {
            SurfaceDriver::Cpu => target
                .cpu(&mut self.containers.light_row)
                .draw_surface(draw),
            SurfaceDriver::Backend(backend) => {
                if backend.draw(target, draw).is_err() {
                    self.surfaces = SurfaceDriver::Failed;
                }
            }
            // draw_frame will replay from a clean target before submission.
            SurfaceDriver::Failed => {}
        }
    }
}
