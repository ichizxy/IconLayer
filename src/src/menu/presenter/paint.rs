use super::{
    Row, Style,
    layout::{Panel, Scale},
    material::Plates,
};
use crate::{
    AppResult,
    pixels::{Dib, Image},
    settings::{
        self, Design, MenuMaterial,
        theme::{self, Canvas, mix, rect, rgb},
    },
    shell::error,
    text::Font,
};
use std::{cell::RefCell, collections::HashMap};
use ui_core::Family;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmIsCompositionEnabled, Gdi::*},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

#[derive(Clone, Copy)]
pub(crate) struct Face {
    pub colors: theme::Palette,
    pub icon: u32,
    pub active: u32,
    pub radius: i32,
    material: MenuMaterial,
}

impl Style {
    // Popups snapshot the owning Session at open. Settings instead passes
    // its unsaved draft, so neither path depends on an ambient paint scope.
    pub(crate) fn face(self, design: Design, material: MenuMaterial) -> Face {
        let day = self == Style::Builtin;
        let color = |light, dark| if day { light } else { dark };
        let mut a = theme::Palette::styled(design, !day, false);
        if day {
            a.paper = mix(a.paper, a.soft, 128);
            a.hover = a.active;
        }
        if material != MenuMaterial::Default {
            a.muted = color(0x394e64, 0xdbe6f5);
            a.disabled = color(0x647487, 0xa5b5c8);
            a.line = color(0xb1c4d3, 0x506478);
            a.hover = color(0xffffff, 0x445975);
            if material == MenuMaterial::Acrylic {
                a.hover = color(0xe1dcea, 0x56485b);
                a.line = color(0xd3cdd4, 0x5d5360);
                if design.family() == Family::Island {
                    a.accent = color(0x6c4d8a, 0xdfc6ff);
                }
            }
        }
        Face {
            colors: a,
            icon: mix(a.muted, a.accent, 96),
            active: color(mix(a.ink, a.accent, 106), 0xffffff),
            radius: match design.family() {
                Family::Island => 11,
                Family::Deck => 5,
                Family::Index => 2,
            },
            material,
        }
    }
}

impl Face {
    fn system() -> Self {
        let color = |id| unsafe { GetSysColor(id) }.swap_bytes() >> 8;
        let ink = color(COLOR_MENUTEXT);
        let active = color(COLOR_HIGHLIGHTTEXT);
        let mut colors = theme::Palette::new(false, true);
        colors.paper = color(COLOR_MENU);
        colors.border = ink;
        colors.line = ink;
        colors.ink = ink;
        colors.muted = ink;
        colors.hover = color(COLOR_HIGHLIGHT);
        colors.accent = active;
        Self {
            colors,
            icon: ink,
            active,
            radius: 0,
            material: MenuMaterial::Default,
        }
    }

    // Use the actual row height for both real and miniature highlights.
    // Only the paint changes: input and MSAA still share Panel::item.
    pub(crate) fn highlight(self, c: &mut Canvas, r: RECT) {
        let a = self.colors;
        let h = r.bottom - r.top;
        let px = |n| (h * n + 15) / 30;
        let corner = match a.design.family() {
            Family::Island => h / 2,
            Family::Deck => px(3),
            Family::Index => 0,
        };
        if self.material != MenuMaterial::Default || a.design.family() == Family::Deck {
            c.panel(r, a.hover, mix(a.hover, a.accent, 76), corner);
        } else {
            c.fill(r, a.hover, corner);
        }
        match a.design.family() {
            Family::Island => {}
            Family::Deck => {
                let left = r.left + px(2);
                let mid = (r.top + r.bottom) / 2;
                let lamp = rect(left, mid - px(2), left + px(4), mid + px(2));
                c.fill(lamp, a.accent, px(2));
            }
            Family::Index => c.fill(
                RECT {
                    right: r.left + px(3),
                    ..r
                },
                a.accent,
                0,
            ),
        }
    }
}

pub(super) struct Skin {
    pub scale: Scale,
    pub alpha: Option<u8>,
    pub radius: i32,
    pub material: MenuMaterial,
    plates: Plates,
    selection: theme::Buffer,
    face: Face,
    caption: Font,
    glyph: Font,
    arrow: Font,
    icons: RefCell<HashMap<usize, Option<Dib>>>,
}

/// Image::from_shell takes ownership, so pass it only our copy. Never select
/// a borrowed bitmap into a DC: it may already be in use by the provider.
fn copy_icon(bitmap: HBITMAP) -> Option<Dib> {
    let mut info = BITMAP::default();
    let size = size_of::<BITMAP>() as i32;
    if unsafe { GetObjectW(bitmap.into(), size, Some((&raw mut info).cast())) } != size
        || !(1..=512).contains(&info.bmWidth)
        || !(1..=512).contains(&info.bmHeight)
    {
        return None;
    }
    let copy =
        unsafe { CopyImage(HANDLE(bitmap.0), IMAGE_BITMAP, 0, 0, LR_CREATEDIBSECTION) }.ok()?;
    if copy.0 == bitmap.0 {
        return None;
    }
    let image = Image::from_shell(HBITMAP(copy.0))?;
    let mut dib = Dib::new(image.w, image.h).ok()?;
    dib.pixels().copy_from_slice(&image.data);
    Some(dib)
}

fn font(px: i32, face: PCWSTR) -> AppResult<Font> {
    let h = unsafe {
        CreateFontW(
            -px,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            face,
        )
    };
    if h.is_invalid() {
        return Err("无法创建菜单字体".into());
    }
    Ok(Font(h))
}

impl Skin {
    pub fn detect(scale: Scale) -> AppResult<Self> {
        let mut contrast = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let high = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                Some((&raw mut contrast).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_err()
            || contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
        let composed = unsafe { DwmIsCompositionEnabled() }.is_ok_and(|v| v.as_bool());
        Self::new(scale, high, composed)
    }

    pub fn new(scale: Scale, high: bool, composed: bool) -> AppResult<Self> {
        let face = if high {
            Face::system()
        } else {
            scale
                .style
                .face(settings::menu_design(), settings::menu_material())
        };
        Ok(Self {
            scale,
            face,
            material: face.material,
            plates: Plates::default(),
            selection: theme::Buffer::default(),
            alpha: (!high && composed).then_some(250),
            radius: scale.px(face.radius),
            caption: font(scale.px(14), w!("Microsoft YaHei UI"))?,
            glyph: font(scale.px(15), w!("Segoe MDL2 Assets"))?,
            arrow: font(scale.px(12), w!("Segoe MDL2 Assets"))?,
            icons: RefCell::default(),
        })
    }

    fn bitmap(&self, dc: HDC, rect: RECT, row: &Row) -> bool {
        let key = row.bitmap.0 as usize;
        if row.bitmap.is_invalid() || key <= HBMMENU_POPUP_MINIMIZE.0 as usize {
            return false;
        }
        let mut icons = self.icons.borrow_mut();
        // Bound GDI usage when scrolling large, extension-provided lists.
        if icons.len() >= 128 && !icons.contains_key(&key) {
            icons.clear();
        }
        let Some(icon) = icons.entry(key).or_insert_with(|| copy_icon(row.bitmap)) else {
            return false;
        };
        let edge = icon.w.max(icon.h);
        let fit = |n: i32| ((n * self.scale.px(16) + edge / 2) / edge).max(1);
        let (w, h) = (fit(icon.w), fit(icon.h));
        let x = (rect.left + rect.right - w) / 2;
        let y = (rect.top + rect.bottom - h) / 2;
        let blend = BLENDFUNCTION {
            SourceConstantAlpha: if row.enabled() { 255 } else { 110 },
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        unsafe { AlphaBlend(dc, x, y, w, h, icon.dc, 0, 0, icon.w, icon.h, blend) }.as_bool()
    }

    pub fn width(&self, rows: &[Row]) -> AppResult<i32> {
        let dib = Dib::new(1, 1)?;
        unsafe { SelectObject(dib.dc, self.caption.0.into()) };
        let mut largest = 0;
        for row in rows {
            let caption = width(dib.dc, &row.caption().0)?;
            let shortcut = width(dib.dc, row.parts().1)?;
            let gap = if shortcut == 0 { 0 } else { self.scale.px(26) };
            let check = if row.checked && !row.bitmap.is_invalid() {
                self.scale.px(23)
            } else {
                0
            };
            largest = largest.max(caption + gap + shortcut + check);
        }
        Ok(largest + self.scale.title() + self.scale.end())
    }

    pub fn render(&self, panel: &Panel, dib: &Dib) -> AppResult<()> {
        let dc = dib.dc;
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return Err("菜单绘制缓冲区不可用".into());
        }
        let result = self.draw(panel, dib);
        unsafe {
            let _ = RestoreDC(dc, saved);
        }
        result
    }

    // Select synchronously, including across submenu boundaries. Composite
    // just this row over its actual material, not an opaque placeholder.
    fn highlight(&self, dc: HDC, w: i32, top: i32, bottom: i32) -> AppResult<()> {
        let c = self.face.colors;
        let s = self.scale;
        let pad = s.pad();
        if self.radius == 0 {
            fill(dc, c.hover, pad, top, w - pad, bottom, 0);
            return Ok(());
        }
        let (width, h) = (w - 2 * pad, bottom - top);
        let mut copied = Ok(());
        self.selection
            .paint(dc, rect(pad, top, w - pad, bottom), |image| {
                copied = unsafe { BitBlt(image.dc, 0, 0, width, h, Some(dc), pad, top, SRCCOPY) };
                let mut row = Canvas {
                    image,
                    dpi: s.dpi as i32,
                    colors: c,
                };
                self.face.highlight(&mut row, rect(0, 0, width, h));
            })?;
        copied.map_err(error)
    }

    fn draw(&self, panel: &Panel, dib: &Dib) -> AppResult<()> {
        let dc = dib.dc;
        let c = self.face.colors;
        let scale = self.scale;
        let w = dib.w;
        let h = dib.h;
        unsafe {
            SetBkMode(dc, TRANSPARENT);
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
        }
        if self.material == MenuMaterial::Default {
            fill(dc, c.border, 0, 0, w, h, 0);
            fill(dc, c.paper, 1, 1, w - 1, h - 1, (self.radius - 1).max(0));
        } else {
            self.plates
                .draw(dib, scale.style, self.material, self.radius)?;
        }
        let view = panel.viewport();
        let offset = panel.area.top;
        if panel.arrow > 0 {
            for (dir, top, symbol) in [
                (-1, scale.pad(), "\u{e70e}"),
                (1, view.bottom - offset, "\u{e70d}"),
            ] {
                let color = if panel.can_scroll(dir) {
                    self.face.icon
                } else {
                    c.disabled
                };
                let r = RECT {
                    left: 0,
                    right: w,
                    top,
                    bottom: top + panel.arrow,
                };
                text(dc, r, &self.arrow, color, symbol, DT_CENTER);
            }
        }
        unsafe {
            IntersectClipRect(dc, 1, view.top - offset, w - 1, view.bottom - offset);
        }
        for i in panel.visible() {
            let row = &panel.rows[i];
            let r = panel.item(i);
            let top = r.top - offset;
            let bottom = r.bottom - offset;
            if row.separator() {
                let y = (top + bottom) / 2;
                let start = if c.design.family() == Family::Index {
                    scale.title()
                } else {
                    scale.px(11)
                };
                fill(dc, c.line, start, y, w - scale.px(11), y + 1, 0);
                continue;
            }
            let hot = panel.selected == Some(i);
            if hot {
                self.highlight(dc, w, top, bottom)?;
            }
            let ink = |base| {
                if !row.enabled() {
                    c.disabled
                } else if hot {
                    self.face.active
                } else {
                    base
                }
            };
            let rect = |left, right| RECT {
                left,
                top,
                right,
                bottom,
            };
            let slot = rect(scale.px(9), scale.px(34));
            let bitmap = self.bitmap(dc, slot, row);
            if !bitmap {
                let icon = if row.checked { "\u{e73e}" } else { &row.icon };
                let color = if self.radius != 0 && hot && row.enabled() {
                    c.accent
                } else {
                    ink(self.face.icon)
                };
                text(dc, slot, &self.glyph, color, icon, DT_CENTER);
            }
            let (label, shortcut) = row.parts();
            let mut right = w - scale.end();
            if row.submenu() {
                text(
                    dc,
                    rect(right, w - scale.px(7)),
                    &self.arrow,
                    ink(c.ink),
                    "\u{e76c}",
                    DT_CENTER,
                );
            }
            if !shortcut.is_empty() {
                let end = if row.submenu() {
                    right
                } else {
                    w - scale.px(14)
                };
                unsafe {
                    SelectObject(dc, self.caption.0.into());
                }
                let start =
                    (end - width(dc, shortcut)?).max((scale.title() + scale.px(64)).min(w / 2));
                text(
                    dc,
                    rect(start, end),
                    &self.caption,
                    ink(c.muted),
                    shortcut,
                    DT_RIGHT | DT_NOPREFIX,
                );
                right = start - scale.px(8);
            }
            if bitmap && row.checked {
                text(
                    dc,
                    rect(right - scale.px(20), right),
                    &self.glyph,
                    ink(self.face.icon),
                    "\u{e73e}",
                    DT_CENTER,
                );
                right -= scale.px(23);
            }
            text(
                dc,
                rect(scale.title(), right),
                &self.caption,
                ink(c.ink),
                label,
                DT_LEFT,
            );
        }
        Ok(())
    }
}

#[test]
fn tinted_surfaces_keep_captions_and_shortcuts_legible() -> AppResult<()> {
    fn luminance(rgb: u32) -> f32 {
        let linear = |shift| {
            let v = ((rgb >> shift) & 255u32) as f32 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
    }
    crate::check::menus::private(|| {
        for style in [Style::Builtin, Style::Custom] {
            for material in [
                MenuMaterial::Cloud,
                MenuMaterial::Acrylic,
                MenuMaterial::Glass,
            ] {
                let mut dib = Dib::new(312, 255)?;
                Plates::default().draw(&dib, style, material, 12)?;
                for design in Design::ALL {
                    let face = style.face(design, material);
                    let palette = face.colors;
                    let mut min = [f32::MAX; 3];
                    let inks = [palette.ink, palette.muted, palette.disabled].map(luminance);
                    for row in dib.pixels().chunks_exact(312).skip(12).take(231) {
                        for &bg in &row[12..300] {
                            let paper = luminance(bg);
                            for (limit, ink) in min.iter_mut().zip(inks) {
                                *limit =
                                    limit.min((paper.max(ink) + 0.05) / (paper.min(ink) + 0.05));
                            }
                        }
                    }
                    println!(
                        "{design:?} {style:?} {material:?} minimum caption/shortcut/disabled contrast {min:.2?}"
                    );
                    assert!(min[0] >= 4.5 && min[1] >= 4.5 && min[2] >= 3.);
                }
            }
        }
        Ok(())
    })
}

#[test]
fn copying_a_shell_bitmap_preserves_alpha_and_never_consumes_the_handle() -> AppResult<()> {
    let mut source = Dib::new(2, 2)?;
    let pixels = [0x00000000, 0xff1c5894, 0x80302010, 0xffffffff];
    source.pixels().copy_from_slice(&pixels);
    let handle = source.unselect();
    for _ in 0..2 {
        let mut icon = copy_icon(handle).ok_or("无法复制菜单位图")?;
        assert_eq!(icon.pixels(), &pixels);
    }
    assert_eq!(source.pixels(), &pixels);
    Ok(())
}

fn width(dc: HDC, value: &str) -> AppResult<i32> {
    if value.is_empty() {
        return Ok(0);
    }
    let mut size = SIZE::default();
    unsafe { GetTextExtentPoint32W(dc, &value.encode_utf16().collect::<Vec<_>>(), &mut size) }
        .ok()
        .map_err(error)?;
    Ok(size.cx)
}

fn text(dc: HDC, mut r: RECT, font: &Font, color: u32, s: &str, align: DRAW_TEXT_FORMAT) {
    if s.is_empty() || r.left >= r.right {
        return;
    }
    unsafe {
        SelectObject(dc, font.0.into());
        SetTextColor(dc, rgb(color));
        DrawTextW(
            dc,
            &mut s.encode_utf16().collect::<Vec<_>>(),
            &mut r,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | align,
        );
    }
}

fn fill(dc: HDC, color: u32, x: i32, y: i32, right: i32, bottom: i32, radius: i32) {
    unsafe {
        SetDCBrushColor(dc, rgb(color));
        if radius == 0 {
            FillRect(
                dc,
                &RECT {
                    left: x,
                    top: y,
                    right,
                    bottom,
                },
                HBRUSH(GetStockObject(DC_BRUSH).0),
            );
        } else {
            let _ = RoundRect(dc, x, y, right + 1, bottom + 1, 2 * radius, 2 * radius);
        }
    }
}
