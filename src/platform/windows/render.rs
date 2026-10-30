use super::wide;
use crate::{
    application::{AppResult, box_session::BoxSession},
    domain::layout::Rect,
    ui::box_view::BoxView,
};
use std::ptr::null_mut;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

use super::bitmap::Bitmap as Surface;
mod background;
#[cfg(test)]
mod checks;
mod folders;
mod items;
mod surface;

fn color(r: u32, g: u32, b: u32, alpha: u32) -> u32 {
    (alpha << 24) | ((r * alpha / 255) << 16) | ((g * alpha / 255) << 8) | (b * alpha / 255)
}

pub fn draw(
    background: HWND,
    foreground: HWND,
    app: &BoxSession,
    view: &BoxView,
    region_input: bool,
) -> AppResult<()> {
    if app.presentation.desktop.is_some() {
        // Temporary drop receivers have no visible content. Loose desktop icons
        // are rendered and operated by Explorer, never by our bitmap renderer.
        return Ok(());
    }
    let (back, front) = compose(app, view, region_input)?;
    back.upload(background, app.layout.rect.x, app.layout.rect.y)?;
    if region_input {
        super::input_region::update(foreground, app, view)?;
    } else {
        front.upload(foreground, app.layout.rect.x, app.layout.rect.y)?;
    }
    Ok(())
}
fn compose(app: &BoxSession, view: &BoxView, region_input: bool) -> AppResult<(Surface, Surface)> {
    let w = app.layout.rect.width;
    let h = view.height(app);
    let mut back = Surface::new(w, h)?;
    let mut front = Surface::new(w, h)?;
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
        // The legacy input mode also uses the exact clipped item regions.
        if !region_input {
            for (left, right) in view.interactive_spans(app, y) {
                front.pixels()[(y * w + left) as usize..(y * w + right) as usize].fill(0x01000000);
            }
        }
    }
    background::draw(&mut back, app, view);
    let mut text = Surface::new(w, h)?;
    // SAFETY: font selected only into owned DC; all UTF-16 buffers live through DrawTextW.
    unsafe {
        let font = CreateFontW(
            -view.px(app
                .presentation
                .dock
                .as_ref()
                .map_or(14, |d| i32::from(d.options.name_size))),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        if font.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let old = SelectObject(text.dc, font);
        SetBkMode(text.dc, TRANSPARENT as i32);
        SetTextColor(text.dc, 0x00ffffff);
        if let Some(dock) = &app.presentation.dock {
            // Keep the grip inside the currently visible tray; its shape and
            // size are independent of the configurable item-name font.
            let tray = view.dock_visible_rect(app);
            let ink = app.appearance.text;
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
                front.fill(
                    Rect {
                        x,
                        y,
                        width: view.px(2).max(1),
                        height: view.px(2).max(1),
                    }
                    .intersection(tray),
                    color(u32::from(ink.r), u32::from(ink.g), u32::from(ink.b), 220),
                );
            }
        } else if view.has_title(app) {
            label(
                text.dc,
                &app.title,
                Rect {
                    x: view.px(14),
                    y: view.px(9),
                    width: w - view.px(100),
                    height: view.px(26),
                },
            );
            label(
                text.dc,
                if app.layout.collapsed { "+" } else { "−" },
                Rect {
                    x: w - view.px(66),
                    y: view.px(9),
                    width: view.px(25),
                    height: view.px(26),
                },
            );
            label(
                text.dc,
                "×",
                Rect {
                    x: w - view.px(30),
                    y: view.px(9),
                    width: view.px(25),
                    height: view.px(26),
                },
            );
        }
        if !app.layout.collapsed {
            let viewport = view.viewport(app);
            let saved_dc = SaveDC(text.dc);
            IntersectClipRect(
                text.dc,
                viewport.x,
                viewport.y,
                viewport.x + viewport.width,
                viewport.y + viewport.height,
            );
            items::draw(&mut front, text.dc, app, view, viewport);
            folders::marker(&mut front, app, view, viewport);
            if saved_dc != 0 {
                RestoreDC(text.dc, saved_dc);
            } else {
                SelectClipRgn(text.dc, null_mut());
            }
            if view.has_status(app) {
                label(
                    text.dc,
                    &app.status,
                    Rect {
                        x: view.px(14),
                        y: h - view.px(26),
                        width: w - view.px(28),
                        height: view.px(22),
                    },
                );
            }
        }
        GdiFlush();
        SelectObject(text.dc, old);
        DeleteObject(font);
    }
    if let Some(rect) = app.selection_box {
        front.fill(
            Rect {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: 2,
            },
            color(120, 210, 245, 255),
        );
        front.fill(
            Rect {
                x: rect.x,
                y: rect.y + rect.height - 2,
                width: rect.width,
                height: 2,
            },
            color(120, 210, 245, 255),
        );
        front.fill(
            Rect {
                x: rect.x,
                y: rect.y,
                width: 2,
                height: rect.height,
            },
            color(120, 210, 245, 255),
        );
        front.fill(
            Rect {
                x: rect.x + rect.width - 2,
                y: rect.y,
                width: 2,
                height: rect.height,
            },
            color(120, 210, 245, 255),
        );
    }
    // GDI text is rendered to a separate white mask; tint coverage separately
    // premultiplied pixels, preserving alpha on untouched interactive areas.
    let header_end = if view.has_title(app) {
        (view.px(40) * w) as usize
    } else {
        0
    };
    for (index, (destination, mask)) in front.pixels().iter_mut().zip(text.pixels()).enumerate() {
        let coverage = (*mask & 255)
            .max((*mask >> 8) & 255)
            .max((*mask >> 16) & 255);
        if coverage != 0 {
            let ink = if index < header_end {
                app.appearance.title_text
            } else {
                app.appearance.text
            };
            let inverse = 255 - coverage;
            let a = coverage + ((*destination >> 24) * inverse / 255);
            let r =
                u32::from(ink.r) * coverage / 255 + (((*destination >> 16) & 255) * inverse / 255);
            let g =
                u32::from(ink.g) * coverage / 255 + (((*destination >> 8) & 255) * inverse / 255);
            let b = u32::from(ink.b) * coverage / 255 + ((*destination & 255) * inverse / 255);
            *destination = (a << 24) | (r << 16) | (g << 8) | b;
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

unsafe fn label(dc: HDC, value: &str, r: Rect) {
    let mut bounds = RECT {
        left: r.x,
        top: r.y,
        right: r.x + r.width,
        bottom: r.y + r.height,
    };
    let value = wide(value);
    // SAFETY: bounds/value/DC valid for synchronous call, -1 uses terminating NUL.
    unsafe {
        DrawTextW(
            dc,
            value.as_ptr(),
            -1,
            &mut bounds,
            DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
}
