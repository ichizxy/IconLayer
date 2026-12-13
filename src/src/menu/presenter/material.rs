//! Immutable artwork cached by panel size for the lifetime of one popup menu.
//! Neither the menu nor its preview reads what's behind the HWND.
use super::Style;
use crate::{
    AppResult,
    pixels::{Dib, fade},
    settings::MenuMaterial,
    shell::error,
};
use std::{cell::RefCell, collections::VecDeque};
use windows::Win32::{Foundation::RECT, Graphics::Gdi::*};

pub(super) fn plain(style: Style) -> u32 {
    match style {
        Style::Builtin => 0xf9fafc,
        Style::Custom => 0x24272e,
    }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let k = (t.clamp(0., 1.) * 255. + 0.5) as u32;
    fade(a, 255 - k) + fade(b, k)
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn grain(rgb: u32, noise: i32) -> u32 {
    let channel = |shift| (((rgb >> shift) & 255u32) as i32 + noise).clamp(0, 255) as u32;
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn paint(pixels: &mut [u32], width: usize, style: Style, material: MenuMaterial, radius: i32) {
    use MenuMaterial::*;
    if material == Default {
        pixels.fill(0xff000000 | plain(style));
        return;
    }
    let height = pixels.len() / width;
    let radius = radius as f32;
    let tone = |light, dark| if style == Style::Builtin { light } else { dark };
    let rim = match material {
        Cloud => tone(0x91adbf, 0x537488),
        Acrylic => tone(0xb9b2b4, 0x706775),
        _ => tone(0x7797b3, 0x6887a2),
    };
    let mut seed = 0x9e3779b9_u32;
    for col in 0..width {
        let x = (col as f32 + 0.5) / width as f32;
        let dx = col.min(width - 1 - col) as f32 + 0.5;
        // Contours run across the panel, not across individual items.
        let far = 0.28 + 0.13 * (x * 4.6 + 0.65).sin() + 0.035 * (x * 11.).sin();
        let middle = 0.53 + 0.13 * (x * 5.2 - 1.6).sin() + 0.04 * (x * 9.).sin();
        let near = 0.78 + 0.12 * (x * 4.9 + 2.5).sin() + 0.045 * (x * 8.5).sin();
        for row in 0..height {
            let y = (row as f32 + 0.5) / height as f32;
            let mut color = match material {
                Cloud => {
                    let sky = mix(
                        tone(0xc5e4f3, 0x254769),
                        tone(0xf9fffd, 0x18283e),
                        y * 2. + x * 0.4,
                    );
                    let mist = mix(tone(0xd4defa, 0x393f66), tone(0xfafaff, 0x202842), x);
                    let pool = mix(tone(0xf1fffe, 0x1e3240), tone(0xb6e6e8, 0x1b505e), x);
                    let light = mix(tone(0xc5e7f5, 0x244863), tone(0xfdffff, 0x182a3f), x);
                    let mut c = mix(sky, mist, smooth((y - far) * 9. + 0.5));
                    c = mix(c, pool, smooth((y - middle) * 12. + 0.5));
                    c = mix(c, light, smooth((y - near) * 8. + 0.5));
                    let wisp = 1. - ((y - near - 0.012) * 24.).abs();
                    mix(c, tone(0xffffff, 0x88ccdb), smooth(wisp) * 0.24)
                }
                Acrylic => {
                    // Two broad, defocused lights and stable monochrome grain.
                    let c = mix(
                        tone(0xfff3e3, 0x483835),
                        tone(0xe4e3f6, 0x2d2b42),
                        smooth(x * 0.6 + y * 0.7),
                    );
                    let bloom = 1. - (x - 0.87).powi(2) - (y - 0.1).powi(2);
                    let c = mix(c, tone(0xfffdf9, 0x23242d), smooth(bloom) * 0.86);
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let noise = (seed >> 28) as i32 + ((seed >> 24) & 15) as i32 - 15;
                    grain(c, noise / 2)
                }
                Glass => {
                    let u = x * 0.75 + y * 0.55;
                    let base = mix(
                        tone(0xf8feff, 0x243447),
                        tone(0xc2def8, 0x173e55),
                        smooth(u * 0.87),
                    );
                    let shine = smooth((u - 0.31) * 5.) * (1. - smooth((u - 0.53) * 64.))
                        + smooth((u - 0.76) * 22.) * (1. - smooth((u - 0.81) * 4.)) * 0.6;
                    mix(base, tone(0xffffff, 0x506684), shine * 0.60)
                }
                Default => unreachable!(),
            };
            if radius > 0. {
                let dy = row.min(height - 1 - row) as f32 + 0.5;
                let edge = if dx < radius && dy < radius {
                    radius - ((radius - dx).powi(2) + (radius - dy).powi(2)).sqrt()
                } else {
                    dx.min(dy)
                };
                if material == Glass && edge < radius {
                    let bevel = smooth(1. - edge / radius);
                    color = mix(color, tone(0x8daebe, 0x071329), bevel * 0.44);
                    let glint = (1. - (edge - 1.6).abs() / 1.25).max(0.);
                    color = mix(color, tone(0xffffff, 0xcdeeff), glint * (1. - 0.46 * y));
                }
                color = mix(rim, color, edge - 0.5);
            }
            pixels[row * width + col] = color | 0xff000000;
        }
    }
}

// Style, DPI and material are fixed for a Skin. Keep just enough sizes for a
// cascade; passing over many unrelated Shell branches must not retain them all.
#[derive(Default)]
pub(super) struct Plates(RefCell<VecDeque<Dib>>);

impl Plates {
    pub fn draw(
        &self,
        target: &Dib,
        style: Style,
        material: MenuMaterial,
        radius: i32,
    ) -> AppResult<()> {
        let (w, h) = (target.w, target.h);
        let mut cache = self.0.borrow_mut();
        if let Some(i) = cache.iter().position(|d| (d.w, d.h) == (w, h)) {
            cache.swap(0, i);
        } else {
            if cache.len() == 3 {
                cache.pop_back();
            }
            let mut plate = Dib::new(w, h)?;
            paint(plate.pixels(), w as usize, style, material, radius);
            cache.push_front(plate);
        }
        unsafe { BitBlt(target.dc, 0, 0, w, h, Some(cache[0].dc), 0, 0, SRCCOPY) }.map_err(error)
    }
}

/// Settings supplies the clip, labels and selection frame.
pub(crate) fn material_preview(dc: HDC, r: RECT, style: Style, material: MenuMaterial) -> bool {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let Ok(mut dib) = Dib::new(w, h) else {
        return false;
    };
    paint(dib.pixels(), w as usize, style, material, 0);
    unsafe { BitBlt(dc, r.left, r.top, w, h, Some(dib.dc), 0, 0, SRCCOPY) }.is_ok()
}

#[test]
fn hover_reuses_the_plate_and_retention_is_bounded() -> AppResult<()> {
    crate::check::menus::private(|| {
        let cache = Plates::default();
        let draw = |dib: &Dib| cache.draw(dib, Style::Custom, MenuMaterial::Acrylic, 12);
        let mut root = Dib::new(312, 440)?;
        draw(&root)?;
        let handle = cache.0.borrow()[0].bitmap;
        let first = root.image();
        for _ in 0..64 {
            root.pixels().fill(0);
            draw(&root)?;
        }
        assert_eq!(root.pixels(), first.data);
        assert_eq!(cache.0.borrow()[0].bitmap, handle);
        for h in 250..260 {
            draw(&Dib::new(312, h)?)?;
        }
        assert_eq!(cache.0.borrow().len(), 3);
        Ok(())
    })
}
