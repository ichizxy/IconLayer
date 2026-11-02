use crate::{
    application::{AppResult, box_session::BoxSession},
    domain::layout::Rect,
    ui::box_view::BoxView,
};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

use super::bitmap::Bitmap as Surface;
mod background;
mod bitmaps;
mod canvas;
use canvas::{Canvas, CanvasCache};
#[cfg(test)]
mod checks;
#[cfg(test)]
mod desktop_checks;
mod folders;
mod font;
#[cfg(test)]
mod frame_checks;
mod items;
mod recovery;
mod surface;

fn color(r: u32, g: u32, b: u32, alpha: u32) -> u32 {
    (alpha << 24) | ((r * alpha / 255) << 16) | ((g * alpha / 255) << 8) | (b * alpha / 255)
}

#[derive(Default)]
pub(super) struct Renderer {
    cache: CanvasCache,
    surfaces: Option<(Surface, Surface)>,
}
#[derive(Default, serde::Serialize)]
pub(super) struct BitmapMetrics {
    pub uploads: u64,
    pub hits: u64,
    pub entries: usize,
    pub charged_bytes: usize,
}
impl Renderer {
    pub fn release_surfaces(&mut self) {
        self.surfaces = None;
    }
    pub fn bitmap_metrics(&self) -> BitmapMetrics {
        self.cache.bitmap_metrics()
    }
    pub fn settings_changed(&mut self) {
        self.cache.reset();
    }
    pub fn draw(
        &mut self,
        background: HWND,
        foreground: HWND,
        app: &BoxSession,
        view: &BoxView,
        region_input: bool,
    ) -> AppResult<()> {
        if app.presentation.desktop.is_some() && !app.desktop_grid_active() {
            // M0 keeps native ownership until the M1 takeover transaction is
            // validated. Temporary drop receivers still have no visible content.
            return Ok(());
        }
        let (back, front) = recovery::compose(&mut self.cache, |cache| {
            compose_reusing(app, view, region_input, cache, self.surfaces.take())
        })?;
        back.upload(background, app.layout.rect.x, app.layout.rect.y)?;
        if !region_input {
            front.upload(foreground, app.layout.rect.x, app.layout.rect.y)?;
        }
        // Explicit hit geometry is retained for both input surface backends.
        super::input_region::update(foreground, app, view)?;
        self.surfaces = Some((back, front));
        Ok(())
    }
}
#[cfg(test)]
fn compose(app: &BoxSession, view: &BoxView, region_input: bool) -> AppResult<(Surface, Surface)> {
    compose_cached(app, view, region_input, &mut CanvasCache::default())
}
#[cfg(test)]
fn compose_cached(
    app: &BoxSession,
    view: &BoxView,
    region_input: bool,
    cache: &mut CanvasCache,
) -> AppResult<(Surface, Surface)> {
    compose_reusing(app, view, region_input, cache, None)
}
fn compose_reusing(
    app: &BoxSession,
    view: &BoxView,
    region_input: bool,
    cache: &mut CanvasCache,
    surfaces: Option<(Surface, Surface)>,
) -> AppResult<(Surface, Surface)> {
    let w = app.layout.rect.width;
    let h = view.height(app);
    // One pair per renderer, replaced on resize. Failed frames drop their pair;
    // target recovery never uploads a partially drawn or stale buffer.
    let (mut back, mut front) = match surfaces.filter(|(back, front)| {
        back.width == w && back.height == h && front.width == w && front.height == h
    }) {
        Some(mut pair) => {
            pair.0.pixels().fill(0);
            pair
        }
        None => (Surface::new(w, h)?, Surface::new(w, h)?),
    };
    if !app.desktop_surface {
        for y in 0..h {
            if let Some((left, right)) = view.visible_span(app, y) {
                let fill = if view.has_title(app) && y < view.px(40) {
                    &app.appearance.title
                } else {
                    &app.appearance.body
                };
                back.pixels()[(y * w + left) as usize..(y * w + right) as usize].fill(color(
                    u32::from(fill.color.r),
                    u32::from(fill.color.g),
                    u32::from(fill.color.b),
                    u32::from(fill.alpha(app.layout.opacity)),
                ));
            }
        }
    }
    if !app.desktop_surface {
        background::draw(&mut back, app, view);
    }
    let font_size = app.presentation.dock.as_ref().map_or_else(
        || cache.font_size() * view.scale,
        |d| view.px(i32::from(d.options.name_size)) as f32,
    );
    let mut canvas = cache.begin(&front, font_size)?;
    let text_color = app.appearance.text;
    let ink = color(
        u32::from(text_color.r),
        u32::from(text_color.g),
        u32::from(text_color.b),
        255,
    );
    let title_color = app.appearance.title_text;
    let title_ink = color(
        u32::from(title_color.r),
        u32::from(title_color.g),
        u32::from(title_color.b),
        255,
    );
    if let Some(dock) = &app.presentation.dock {
        let tray = view.dock_visible_rect(app);
        for offset in [-6, 0, 6] {
            let (x, y) = if dock.options.vertical() {
                (
                    tray.x + tray.width / 2 + view.px(offset),
                    tray.y + view.px(14),
                )
            } else {
                (
                    tray.x + view.px(14),
                    tray.y + tray.height / 2 + view.px(offset),
                )
            };
            canvas.fill(
                Rect {
                    x,
                    y,
                    width: view.px(2).max(1),
                    height: view.px(2).max(1),
                }
                .intersection(tray),
                ink,
            );
        }
    } else if view.has_title(app) {
        for (text, x, width) in [
            (&*app.title, view.px(14), w - view.px(100)),
            (
                if app.layout.collapsed { "+" } else { "−" },
                w - view.px(66),
                view.px(25),
            ),
            ("×", w - view.px(30), view.px(25)),
        ] {
            canvas.label(
                text,
                Rect {
                    x,
                    y: view.px(9),
                    width,
                    height: view.px(26),
                },
                title_ink,
            )?;
        }
    }
    if !app.layout.collapsed {
        let viewport = view.viewport(app);
        canvas.clip(viewport);
        let result = items::draw(&mut canvas, app, view, viewport, ink);
        canvas.unclip();
        result?;
        folders::marker(&mut canvas, app, view, viewport);
        if view.has_status(app) {
            canvas.label(
                &app.status,
                Rect {
                    x: view.px(14),
                    y: h - view.px(26),
                    width: w - view.px(28),
                    height: view.px(22),
                },
                ink,
            )?;
        }
    }
    if let Some(rect) = app.selection_box {
        canvas.fill(
            Rect {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: 2,
            },
            color(120, 210, 245, 255),
        );
        canvas.fill(
            Rect {
                x: rect.x,
                y: rect.y + rect.height - 2,
                width: rect.width,
                height: 2,
            },
            color(120, 210, 245, 255),
        );
        canvas.fill(
            Rect {
                x: rect.x,
                y: rect.y,
                width: 2,
                height: rect.height,
            },
            color(120, 210, 245, 255),
        );
        canvas.fill(
            Rect {
                x: rect.x + rect.width - 2,
                y: rect.y,
                width: 2,
                height: rect.height,
            },
            color(120, 210, 245, 255),
        );
    }
    canvas.finish()?;
    // D2D clears the frame; add the legacy input alpha only after drawing.
    if !region_input {
        for y in 0..h {
            for (left, right) in view.interactive_spans(app, y) {
                for pixel in &mut front.pixels()[(y * w + left) as usize..(y * w + right) as usize]
                {
                    if *pixel == 0 {
                        *pixel = 0x01000000;
                    }
                }
            }
        }
    }
    if app.presentation.dock.is_some() {
        for y in 0..h {
            let row = &mut front.pixels()[(y * w) as usize..((y + 1) * w) as usize];
            if let Some((left, right)) = view.visible_span(app, y) {
                row[..left as usize].fill(0);
                row[right as usize..].fill(0);
            } else {
                row.fill(0);
            }
        }
    }
    if region_input {
        for (destination, source) in back.pixels().iter_mut().zip(front.pixels()) {
            let inverse = 255 - (*source >> 24);
            let a = (*source >> 24) + (*destination >> 24) * inverse / 255;
            let r = ((*source >> 16) & 255) + ((*destination >> 16) & 255) * inverse / 255;
            let g = ((*source >> 8) & 255) + ((*destination >> 8) & 255) * inverse / 255;
            let b = (*source & 255) + (*destination & 255) * inverse / 255;
            *destination = (a << 24) | (r << 16) | (g << 8) | b;
        }
    }
    Ok((back, front))
}
