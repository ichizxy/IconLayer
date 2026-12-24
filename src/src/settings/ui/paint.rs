//! Draw only the chrome and miniature previews. All interactive rectangles
//! are real HWNDs; the system still owns focus, toggles and keyboard input.
use super::*;
use crate::{
    settings::theme::{self, Button, Palette, State, mix, rgb, system},
    text::{Font, LabelFont},
};
use desktop_settings::layout::{DipRect, rect};
use ui_core::Emblem;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
mod chrome;
mod icons;

pub(super) const SEARCH_HINT: PCWSTR = w!("搜索菜单项");

// Windows draws EM_SETCUEBANNER in fixed gray even on a dark edit field.
// Only replace the idle hint, never the edit text, caret, selection or IME.
pub(super) fn edit_hint(edit: HWND, palette: Palette) {
    unsafe {
        if !palette.contrast && palette.design.dark(theme::system_dark()) {
            let _ = SetWindowSubclass(edit, Some(hint_proc), 1, rgb(palette.muted).0 as usize);
        } else {
            let _ = RemoveWindowSubclass(edit, Some(hint_proc), 1);
        }
    }
}

unsafe extern "system" fn hint_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    ink: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(h, Some(hint_proc), id);
        }
        if matches!(msg, WM_PAINT | WM_PRINTCLIENT)
            && GetFocus() != h
            && GetWindowTextLengthW(h) == 0
        {
            let mut hint = [0u16; 128];
            if send(h, EM_GETCUEBANNER, hint.as_mut_ptr() as _, hint.len() as _) == 0
                || hint[0] == 0
            {
                return DefSubclassProc(h, msg, w, l);
            }
            let n = hint.iter().position(|v| *v == 0).unwrap_or(hint.len());
            let mut ps = PAINTSTRUCT::default();
            let dc = if msg == WM_PAINT {
                BeginPaint(h, &mut ps)
            } else {
                HDC(w.0 as _)
            };
            let saved = SaveDC(dc);
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            let brush = send(
                GetParent(h).unwrap_or_default(),
                WM_CTLCOLOREDIT,
                dc.0 as _,
                h.0 as _,
            );
            FillRect(dc, &r, HBRUSH(brush as _));
            SelectObject(dc, HGDIOBJ(send(h, WM_GETFONT, 0, 0) as _));
            SetTextColor(dc, COLORREF(ink as u32));
            SetBkMode(dc, TRANSPARENT);
            DrawTextW(
                dc,
                &mut hint[..n],
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_LEFT,
            );
            let _ = RestoreDC(dc, saved);
            if msg == WM_PAINT {
                let _ = EndPaint(h, &ps);
            }
            return LRESULT(0);
        }
        DefSubclassProc(h, msg, w, l)
    }
}

// The embedded desktop sample reflects the chosen label style, not the
// appearance of the settings window that surrounds it.
const PAPER: u32 = Palette::LIGHT.colors.paper;
const INK: u32 = Palette::LIGHT.colors.ink;

pub(super) struct Look {
    pub layout: Layout,
    pub design: Design,
    pub body: Font,
    buffer: theme::Buffer,
    heading: Font,
    title: Font,
    icon: Font,
    sample_icon: Font,
    label: Font,
    sample_art: std::cell::OnceCell<crate::pixels::Image>,
    sample_theme: std::cell::OnceCell<crate::render::selection::Theme>,
    pub contrast: bool,
}

fn inset(r: DipRect, x: i32, y: i32) -> DipRect {
    rect(r.left + x, r.top + y, r.right - x, r.bottom - y)
}

impl Look {
    pub fn folder(&self, item: &NMCUSTOMDRAW, r: RECT, muted: bool) {
        let dc = item.hdc;
        let tree = item.hdr.hwndFrom;
        let target =
            send(tree, TVM_GETNEXTITEM, TVGN_DROPHILITE as usize, 0) == item.dwItemSpec as isize;
        let x = r.left;
        let y = (r.top + r.bottom) / 2;
        let px = |n| self.layout.px(n);
        unsafe {
            let saved = SaveDC(dc);
            let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
            if target {
                let mut area = item.rc;
                SetDCBrushColor(
                    dc,
                    if self.contrast {
                        GetTextColor(dc)
                    } else {
                        rgb(self.palette().blue)
                    },
                );
                FrameRect(dc, &area, brush);
                area = theme::inset(area, 1);
                FrameRect(dc, &area, brush);
            }
            let (back, face) = if self.contrast {
                (GetTextColor(dc), GetTextColor(dc))
            } else if muted {
                (rgb(0x939eac), rgb(0xb3bdc8))
            } else {
                (rgb(0xcd840c), rgb(0xf8bb3d))
            };
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SetDCBrushColor(dc, back);
            let block = |top, right, bottom| {
                let _ = RoundRect(
                    dc,
                    x + px(5),
                    y + top,
                    x + px(right),
                    y + bottom,
                    px(3),
                    px(3),
                );
            };
            block(-px(6), 12, px(1));
            block(-px(4), 21, px(6));
            SetDCBrushColor(dc, face);
            block(-px(2), 21, px(6));
            let _ = RestoreDC(dc, saved);
        }
    }

    pub fn palette(&self) -> Palette {
        Palette::styled(self.design, theme::system_dark(), self.contrast)
    }

    pub fn set_label_font(&mut self, spec: &LabelFont) -> AppResult<()> {
        self.label = Font::for_label(spec, self.layout.dpi as u32, true)?;
        Ok(())
    }

    pub fn new(layout: Layout, prefs: &Preferences) -> AppResult<Self> {
        let font = |px, weight, face| theme::font(layout.px(px), weight, face);
        let contrast = theme::high_contrast();
        let typography = prefs.mode.design().definition().typography;
        let family = HSTRING::from(typography.family);
        let face = PCWSTR(family.as_ptr());
        let icons = w!("Segoe MDL2 Assets");
        Ok(Self {
            layout,
            design: prefs.mode.design(),
            buffer: theme::Buffer::default(),
            body: font(typography.body, 400, face)?,
            heading: font(typography.heading, 600, face)?,
            title: font(typography.title, 600, face)?,
            icon: font(16, 400, icons)?,
            sample_icon: font(11, 400, icons)?,
            sample_art: Default::default(),
            sample_theme: Default::default(),
            label: Font::for_label(&prefs.label_font, layout.dpi as u32, true)?,
            contrast,
        })
    }

    pub fn combo(&self, h: HWND, print: HDC, hot: bool) -> bool {
        let id = unsafe { GetDlgCtrlID(h) };
        if self.contrast {
            // In a compact row the native closed face clips the bottom of
            // Han characters. Centre the same text using system colours;
            // the native combo still owns selection, focus and the list.
            let r = self.layout.at(id);
            if r.bottom - r.top >= 26 {
                return false;
            }
        }
        let a = self.palette();
        theme::Combo {
            buffer: &self.buffer,
            dpi: self.layout.dpi,
            palette: a,
            body: &self.body,
            icon: &self.sample_icon,
            backdrop: if id == SCOPE && !self.layout.sidebar() {
                a.soft
            } else {
                a.paper
            },
        }
        .paint(h, print, hot)
    }

    fn surface(&self, dc: HDC, r: RECT, draw: impl FnOnce(&mut Canvas)) -> AppResult<()> {
        self.buffer.paint(dc, r, |image| {
            let layer = theme::Canvas {
                image,
                dpi: self.layout.dpi,
                colors: self.palette(),
            };
            draw(&mut Canvas { look: self, layer });
        })
    }

    pub fn background(&self, dc: HDC, dialog: &Dialog) -> AppResult<()> {
        let layout = self.layout;
        let mut bounds = RECT::default();
        unsafe { GetClientRect(dialog.hwnd, &mut bounds) }.map_err(error)?;
        if bounds.right == 0 || bounds.bottom == 0 {
            return Ok(());
        }
        let field = layout.search();
        let list = layout.list();
        let a = self.palette();
        self.surface(dc, bounds, |c| {
            c.frame(bounds);
            if dialog.page.get() == ICONS {
                c.icon_settings(dialog);
            } else if dialog.page.get() == APPEAR {
                c.properties(dialog.draft.borrow().grid_spacing);
                c.label_preview(layout.preview(), &dialog.draft.borrow());
            } else if dialog.page.get() == THEME {
                let day = layout.at(DAY);
                if day.left > layout.left() && self.design.theme().supports_scheme() {
                    c.text(
                        rect(layout.left(), day.top, day.left, day.bottom),
                        "颜色模式",
                        &self.body,
                        a.ink,
                        DT_LEFT,
                    );
                }
            } else if dialog.page.get() == MENUS {
                if !layout.sidebar() {
                    let start = layout.at(ORGANIZE).top;
                    let end = layout.at(DESKTOP_SUBMENU).bottom;
                    c.fill(
                        rect(
                            layout.left() - 8,
                            start - 3,
                            layout.w - layout.margin() + 8,
                            end + 3,
                        ),
                        a.paper,
                        c.radius(),
                    );
                }
                if !dialog.editing_tree() {
                    return;
                }
                c.layer.field(
                    native(layout.scale(field)),
                    true,
                    unsafe { GetFocus() } == child(dialog.hwnd, SEARCH),
                    false,
                );
                c.text(
                    rect(field.left, field.top, layout.at(SEARCH).left, field.bottom),
                    "\u{e721}",
                    &self.icon,
                    a.ink,
                    DT_CENTER,
                );
                if !layout.sidebar() {
                    c.panel(list, a.paper, a.line, c.radius());
                }
                c.line(
                    list.left + 1,
                    list.right - 1,
                    layout.toolbar_bottom(),
                    a.line,
                );
            }
        })
    }

    pub fn archive_row(
        &self,
        draw: &DRAWITEMSTRUCT,
        row: &super::super::ArchiveInfo,
    ) -> AppResult<()> {
        let r = draw.rcItem;
        let w = (r.right - r.left) * 96 / self.layout.dpi;
        let h = archive::ROW_HEIGHT;
        let top = if row.display.is_some() { 0 } else { 10 };
        let selected = draw.itemState.0 & ODS_SELECTED.0 != 0;
        self.surface(draw.hDC, r, |c| {
            let a = c.layer.colors;
            c.fill(rect(0, 0, w + 2, h + 2), a.paper, 0);
            if selected {
                c.fill(rect(0, 1, w, h - 1), mix(a.paper, a.accent, 36), c.radius());
                c.fill(rect(0, 16, 3, h - 16), a.accent, 2);
            }
            c.text(
                rect(14, top + 3, w - 116, top + 27),
                &row.created,
                &self.heading,
                a.ink,
                DT_LEFT,
            );
            c.text(
                rect(w - 112, top + 3, w - 14, top + 27),
                row.kind.label(),
                &self.body,
                if selected { a.accent } else { a.muted },
                DT_RIGHT,
            );
            if let Some(display) = &row.display {
                let limit = if w < 390 && display.screens.len() > 2 {
                    1
                } else {
                    2
                };
                c.text(
                    rect(14, 26, w - 10, 46),
                    &display.description(limit),
                    &self.body,
                    a.ink,
                    DT_LEFT,
                );
            }
            c.text(
                rect(14, 46 - top, w - 8, 67 - top),
                &row.details(),
                &self.body,
                a.muted,
                DT_LEFT,
            );
            if draw.itemState.0 & ODS_FOCUS.0 != 0 {
                c.layer
                    .focus(native(self.layout.scale(rect(1, 1, w - 1, h - 1))), false);
            }
        })
    }

    pub fn button(&self, draw: &NMCUSTOMDRAW, dialog: &Dialog) -> bool {
        let id = draw.hdr.idFrom as i32;
        if id == frame::CLOSE {
            return frame::paint(
                draw,
                &self.buffer,
                &dialog.motion,
                self.layout.dpi,
                self.palette(),
            );
        }
        if self.contrast || label(id).is_empty() {
            return false;
        }
        if matches!(id, OPACITY | RADIUS | GRID_WIDTH | GRID_HEIGHT) {
            let mut r = RECT::default();
            if unsafe { GetClientRect(draw.hdr.hwndFrom, &mut r) }.is_err() {
                return false;
            }
            return self
                .surface(draw.hdc, r, |c| {
                    let a = c.layer.colors;
                    c.layer.fill(
                        r,
                        if self.layout.sidebar() || matches!(id, GRID_WIDTH | GRID_HEIGHT) {
                            a.paper
                        } else {
                            a.soft
                        },
                        0,
                    );
                    if c.layer.slider(r, draw, &dialog.motion).focused {
                        c.layer.focus(r, false);
                    }
                })
                .is_ok();
        }
        let ctrl = draw.hdr.hwndFrom;
        let active = send(ctrl, BM_GETCHECK, 0, 0) == BST_CHECKED.0 as isize;
        let state = dialog.motion.button(draw, active);
        let enabled = state.enabled;
        let base = self.layout.at(id);
        let w = base.right - base.left;
        let h = base.bottom - base.top;
        let r = rect(0, 0, w, h);
        let picked = if id == PICK {
            dialog.style().color.map(|c| format!("#{c:06X}"))
        } else {
            None
        };
        let text = picked.as_deref().unwrap_or_else(|| label(id));
        let squeeze = (state.press * 2.).round() as i32;
        let indicator = || dialog.motion.indicator(id, native(self.layout.bounds(id)));
        self.surface(draw.hdc, draw.rc, |c| {
            let sidebar = self.layout.sidebar();
            let a = c.layer.colors;
            let base = match id {
                APPEAR..=ARCHIVES if sidebar => a.soft,
                FIRST_THEME..=LAST_THEME
                | DAY
                | NIGHT
                | WALLPAPER_BLUR
                | WINDOWS_MENU
                | CUSTOM_MENU
                    if !sidebar =>
                {
                    a.soft
                }
                SHAPE..=PICK if !sidebar => a.soft,
                _ => a.paper,
            };
            c.layer.fill(draw.rc, base, 0);
            match id {
                APPEAR..=ARCHIVES => c.nav(draw.rc, state, id, dialog),
                ADD_ITEM..=MORE => {
                    if state.heat > 0. && enabled {
                        c.fill(
                            inset(r, squeeze, squeeze),
                            mix(a.paper, a.hover, (255. * state.heat) as u32),
                            c.radius() + squeeze,
                        );
                    }
                    let color = if enabled { a.ink } else { a.disabled };
                    if matches!(id, MOVE | MORE) {
                        c.text(rect(0, 0, w - 14, h), text, &self.body, color, DT_CENTER);
                        c.text(
                            rect(w - 24, 0, w - 4, h),
                            "\u{e70d}",
                            &self.sample_icon,
                            color,
                            DT_CENTER,
                        );
                    } else if self.layout.toolbar_icons() {
                        let glyph = if id == ADD_ITEM {
                            "\u{e710}"
                        } else {
                            "\u{e7b8}"
                        };
                        c.text(
                            rect(6, 0, 34, h),
                            glyph,
                            &self.icon,
                            if enabled { a.accent } else { color },
                            DT_CENTER,
                        );
                        c.text(rect(36, 0, w, h), text, &self.body, color, DT_LEFT);
                    } else {
                        c.text(r, text, &self.body, color, DT_CENTER);
                    }
                }
                FIRST_THEME..=LAST_THEME => c.theme_card(r, state, id, dialog.scheme()),
                _ => {
                    // Compact pages already use the segment track's surface.
                    if matches!(id, DAY | NIGHT | SHAPE..=PICK) && !sidebar {
                        c.layer.colors.soft = mix(a.soft, a.ink, 20);
                    }
                    let kind = match id {
                        DAY
                        | NIGHT
                        | SYSTEM..=LARGE
                        | GRID_SYSTEM..=GRID_CUSTOM
                        | PLAIN..=DARK
                        | WINDOWS_MENU
                        | SHAPE..=PICK
                        | CUSTOM_MENU => Button::Option(indicator()),
                        BADGES | CHECKS | SHOW_LABELS | WALLPAPER_BLUR | ORGANIZE
                        | DESKTOP_SUBMENU => {
                            Button::Switch(dialog.motion.toggle(id, active, enabled))
                        }
                        SAVE | LOAD_ARCHIVE | CONFIRM_LOAD => Button::Primary,
                        RESET | ICON_RESET => Button::Link,
                        _ => Button::Secondary,
                    };
                    c.layer
                        .button(draw.rc, state, kind, text, &self.body, &self.icon);
                }
            }
            if state.focused {
                c.layer.focus(
                    theme::inset(draw.rc, self.layout.px(squeeze)),
                    matches!(id, SAVE | LOAD_ARCHIVE | CONFIRM_LOAD),
                );
            }
        })
        .is_ok()
    }
}

struct Canvas<'a> {
    look: &'a Look,
    layer: theme::Canvas<'a>,
}

impl Canvas<'_> {
    fn fill(&mut self, r: DipRect, color: u32, radius: i32) {
        let r = native(self.look.layout.scale(r));
        self.layer.fill(r, color, self.look.layout.px(radius));
    }

    fn line(&mut self, left: i32, right: i32, y: i32, color: u32) {
        let mut r = native(self.look.layout.scale(rect(left, y, right, y + 1)));
        r.bottom = r.top + 1;
        self.layer.fill(r, color, 0);
    }

    fn panel(&mut self, r: DipRect, fill: u32, edge: u32, radius: i32) {
        self.layer.panel(
            native(self.look.layout.scale(r)),
            fill,
            edge,
            self.look.layout.px(radius),
        );
    }

    fn text(&self, r: DipRect, text: &str, font: &Font, color: u32, align: DRAW_TEXT_FORMAT) {
        self.layer
            .text(native(self.look.layout.scale(r)), text, font, color, align);
    }

    fn label_preview(&mut self, r: DipRect, draft: &Preferences) {
        let font = &self.look.label;
        let layout = self.look.layout;
        let dip = |px| (px * 96 + layout.dpi - 1) / layout.dpi;
        let mut size = SIZE::default();
        let text = "项目";
        if self.look.contrast {
            self.fill(r, system(COLOR_WINDOW), 5);
        } else {
            self.landscape(r, draft.mode.design().definition().preview);
        }
        unsafe {
            SelectObject(self.layer.image.dc, font.0.into());
            let _ = GetTextExtentPoint32W(
                self.layer.image.dc,
                &text.encode_utf16().collect::<Vec<_>>(),
                &mut size,
            );
        }
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        let x = (r.left + r.right) / 2;
        let name = if draft.show_labels {
            (dip(size.cy) + 8).min(h / 2 + 4)
        } else {
            0
        };
        let preferred = match draft.size {
            Some(IconSize::Small) => 4,
            Some(IconSize::Large) => 8,
            _ => 6,
        };
        let unit = (w / 14).min((h - name - 12) / 6).clamp(3, preferred);
        let y = (r.top + r.bottom - name) / 2;
        // Same self-contained sample at every DPI, never a user's icon.
        let folder =
            |l, t, right, b| rect(x + l * unit, y + t * unit, x + right * unit, y + b * unit);
        self.fill(folder(-4, -3, 0, -1), 0xffb432, 3);
        self.fill(folder(-4, -2, 4, 3), 0xdc8916, 3);
        self.fill(inset(folder(-4, -2, 4, 2), 3, 2), PAPER, 2);
        let face = folder(-4, -1, 4, 3);
        self.fill(face, 0xffb936, 3);
        self.fill(
            DipRect {
                bottom: face.bottom - 2,
                ..face
            },
            0xffcf53,
            3,
        );
        self.fill(
            DipRect {
                bottom: face.top + 2,
                ..face
            },
            0xffe18a,
            2,
        );
        if !draft.show_labels {
            return;
        }
        let half = ((dip(size.cx) + 13) / 2).min(w / 2 - 2);
        let top = y + 3 * unit + 4;
        let band = rect(x - half, top, x + half, top + name - 4);
        let ink = if self.look.contrast {
            system(COLOR_WINDOWTEXT)
        } else {
            match draft.label_style {
                LabelStyle::Native => {
                    self.text(
                        rect(band.left + 1, band.top + 1, band.right + 1, band.bottom + 1),
                        text,
                        font,
                        0x132944,
                        DT_CENTER,
                    );
                    PAPER
                }
                LabelStyle::Light => {
                    self.fill(band, 0xeff6ff, 4);
                    INK
                }
                LabelStyle::Dark => {
                    self.fill(band, 0x1d3149, 4);
                    PAPER
                }
            }
        };
        self.text(band, text, font, ink, DT_CENTER);
    }

    // Miniature desktop shelf: use the candidate design, not the active dialog
    // palette or the independently selected context-menu renderer.
    fn shelf_sample(&mut self, r: DipRect, design: Design) {
        let a = Palette::styled(design, theme::system_dark(), self.look.contrast);
        let radius = design
            .resolve(ui_core::Role::Panel, Default::default())
            .radius;
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        let unit = ((w - 6) / 16).min((h - 4) / 12).clamp(1, 9);
        let x = r.left + (w - 16 * unit) / 2;
        let y = r.top + (h - 10 * unit) * 2 / 3;
        let area = |l, t, right, bottom| {
            rect(
                x + l * unit,
                y + t * unit,
                x + right * unit,
                y + bottom * unit,
            )
        };
        let corner = (radius / 2).min(unit * 2);
        let paper = if design.capabilities().wallpaper_blur && !a.contrast {
            mix(a.paper, design.definition().preview.tint, 32)
        } else {
            a.paper
        };
        self.panel(area(0, 0, 16, 10), paper, a.border, corner);
        if unit >= 5 {
            self.text(area(1, 0, 12, 4), "工作", &self.look.body, a.ink, DT_LEFT);
            self.text(
                area(12, 0, 16, 4),
                "···",
                &self.look.body,
                a.muted,
                DT_CENTER,
            );
        } else {
            self.fill(area(2, 2, 7, 3), a.muted, 1);
        }
        self.line(x + unit, x + 15 * unit, y + 4 * unit, a.border);
        self.fill(area(2, 5, 4, 7), 0xe59925, 1);
        self.fill(area(2, 6, 5, 9), 0xffc443, 1);
        for (l, color) in [(7, 0x3478da), (12, 0x21966e)] {
            self.fill(area(l, 5, l + 2, 9), color, unit / 3);
            if unit >= 3 {
                for row in [6, 7] {
                    self.line(
                        x + l * unit + unit / 2,
                        x + (l + 2) * unit - unit / 2,
                        y + row * unit,
                        0xffffff,
                    );
                }
            }
        }
    }

    fn landscape(&mut self, r: DipRect, preview: ui_core::PreviewStyle) {
        let r = native(self.look.layout.scale(r));
        let frost = preview.frost;
        let radius = self
            .look
            .layout
            .px(preview.radius)
            .min((r.right - r.left) / 2)
            .min((r.bottom - r.top) / 2);
        let stride = self.layer.image.w;
        let pixels = self.layer.image.pixels();
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let [sky, haze, far, middle, near] = preview.colors;
        // Each ridge is shared by every scanline. Evaluate the curves once per
        // column, not for every pixel during keyboard and hover repaints.
        let ridges: Vec<_> = (0..w)
            .map(|x| {
                let u = x as f32 / w as f32;
                let height = |v| v * h as f32;
                if frost {
                    return [
                        height(0.65 + 0.06 * (5.3 * u + 0.7).sin()),
                        height(0.73 - 0.05 * (5.1 * u + 1.4).sin()),
                        height(0.83 - 0.04 * (5.8 * u - 2.).sin()),
                    ];
                }
                [
                    height(0.55 + 0.09 * (7.0 * u + 0.7).sin()),
                    height(0.70 - 0.11 * (6.0 * u + 1.5).sin()),
                    height(0.87 - 0.08 * (6.8 * u - 2.0).sin()),
                ]
            })
            .collect();
        let disc = if !matches!(preview.emblem, Emblem::Sun | Emblem::Moon) {
            0.
        } else {
            (h as f32 * 0.11).min(w as f32 * 0.06)
        };
        let cx = w as f32 * 0.17;
        let cy = h as f32 * 0.19;
        let coverage = |amount: f32| ((amount + 0.5).clamp(0., 1.) * 255.) as u32;
        for y in 0..h {
            let band = mix(
                sky,
                haze,
                (y * if frost { 515 } else { 335 } / h).min(255) as u32,
            );
            let dy = radius - y.min(h - y - 1);
            let (cut, alpha) = if dy > 0 {
                theme::corner(radius, dy)
            } else {
                (0, 255)
            };
            let start = ((r.top + y) * stride + r.left) as usize;
            let row = &mut pixels[start..start + w as usize];
            for x in cut..w as usize - cut {
                let [back, mid, front] = ridges[x];
                let v = y as f32;
                let mut color = if v > front - 0.5 {
                    mix(middle, near, coverage(v - front))
                } else if v > mid - 0.5 {
                    mix(far, middle, coverage(v - mid))
                } else if v > back - 0.5 {
                    mix(band, far, coverage(v - back))
                } else {
                    band
                };
                let (dx, dy) = (x as f32 - cx, v - cy);
                if disc > 0. && dx.abs() <= disc + 1.0 && dy.abs() <= disc + 1.0 {
                    let radius = |x: f32, y: f32| (x * x + y * y).sqrt();
                    let mut amount = coverage(disc - radius(dx, dy));
                    if preview.emblem == Emblem::Moon {
                        amount =
                            amount.min(coverage(radius(dx - disc * 0.55, dy + disc * 0.36) - disc));
                    }
                    color = mix(color, preview.tint, amount);
                }
                if x == cut || x == w as usize - cut - 1 {
                    color = mix(row[x], color, alpha);
                }
                row[x] = color;
            }
        }
    }
}
