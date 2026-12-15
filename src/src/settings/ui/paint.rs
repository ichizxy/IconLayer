//! Draw only the chrome and miniature previews. All interactive rectangles
//! are real HWNDs; the system still owns focus, toggles and keyboard input.
use super::*;
use crate::{
    menu::presenter::{self, Style},
    settings::theme::{self, Button, Palette, State, mix, rgb, system},
    text::{Font, LabelFont},
};
use layout::rect;
use ui_core::Family;
mod chrome;

// The embedded desktop sample reflects the chosen label style, not the
// appearance of the settings window that surrounds it.
const PAPER: u32 = Palette::LIGHT.colors.paper;
const INK: u32 = Palette::LIGHT.colors.ink;

pub(super) struct Look {
    pub layout: Layout,
    pub body: Font,
    buffer: theme::Buffer,
    heading: Font,
    title: Font,
    icon: Font,
    sample: Font,
    sample_icon: Font,
    label: Font,
    pub contrast: bool,
}

fn inset(r: RECT, x: i32, y: i32) -> RECT {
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
                area = inset(area, 1, 1);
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
        Palette::styled(self.layout.design, false, self.contrast)
    }

    fn header(&self) -> Palette {
        let mut a = self.palette();
        if self.layout.design.family() == Family::Deck {
            a = Palette::styled(self.layout.design, true, self.contrast);
        }
        if !self.layout.frosted() && self.layout.design.family() != Family::Index {
            a.paper = a.soft;
        }
        a
    }

    pub fn set_label_font(&mut self, spec: &LabelFont) -> AppResult<()> {
        self.label = Font::for_label(spec, self.layout.dpi as u32, true)?;
        Ok(())
    }

    pub fn new(layout: Layout, spec: &LabelFont) -> AppResult<Self> {
        let font = |px, weight, face| theme::font(layout.px(px), weight, face);
        let contrast = theme::high_contrast();
        let face = w!("Microsoft YaHei UI");
        let icons = w!("Segoe MDL2 Assets");
        Ok(Self {
            layout,
            buffer: theme::Buffer::default(),
            body: font(14, 400, face)?,
            heading: font(15, 600, face)?,
            title: font(19, 600, face)?,
            icon: font(16, 400, icons)?,
            sample: font(11, 400, face)?,
            sample_icon: font(11, 400, icons)?,
            label: Font::for_label(spec, layout.dpi as u32, true)?,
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
            backdrop: if id == SCOPE && a.design.family() != Family::Index && !self.layout.sidebar()
            {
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
            if !dialog.menus.get() {
                c.properties();
                c.label_preview(layout.preview(), &dialog.draft.borrow());
            } else {
                c.layer.field(
                    layout.scale(field),
                    true,
                    unsafe { GetFocus() } == child(dialog.hwnd, SEARCH),
                    false,
                );
                c.text(
                    rect(field.left, field.top, field.left + 32, field.bottom),
                    "\u{e721}",
                    &self.icon,
                    a.ink,
                    DT_CENTER,
                );
                if a.design.family() != Family::Index && !layout.sidebar() {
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

    pub fn button(&self, draw: &NMCUSTOMDRAW, dialog: &Dialog) -> bool {
        let id = draw.hdr.idFrom as i32;
        if id == frame::CLOSE {
            return frame::paint(
                draw,
                &self.buffer,
                &dialog.motion,
                self.layout.dpi,
                self.header(),
            );
        }
        if self.contrast || label(id).is_empty() {
            return false;
        }
        let ctrl = draw.hdr.hwndFrom;
        let active = send(ctrl, BM_GETCHECK, 0, 0) == BST_CHECKED.0 as isize;
        let state = dialog.motion.button(draw, active);
        let State { hot, enabled, .. } = state;
        let base = self.layout.at(id);
        let w = base.right - base.left;
        let h = base.bottom - base.top;
        let r = rect(0, 0, w, h);
        let text = label(id);
        let impulse = (state.rate.abs() / 27.).min(1.);
        let squeeze = (state.press * 2.).round() as i32;
        let indicator = || dialog.motion.indicator(id, self.layout.scale(base));
        self.surface(draw.hdc, draw.rc, |c| {
            let design = self.layout.design;
            let deck = design.family() == Family::Deck;
            if deck && matches!(id, APPEAR | MENUS | FIRST_DESIGN..=LAST_DESIGN) {
                c.layer.colors = Palette::styled(design, true, false);
            }
            let a = c.layer.colors;
            let base = match id {
                APPEAR | MENUS if self.layout.sidebar() => a.soft,
                APPEAR | MENUS | FIRST_DESIGN..=LAST_DESIGN if self.layout.frosted() => a.paper,
                DAY..=NATIVE | DEFAULT_BG..=GLASS if self.layout.sidebar() => a.paper,
                APPEAR | MENUS | FIRST_DESIGN..=LAST_DESIGN | DAY..=NATIVE | DEFAULT_BG..=GLASS
                    if design.family() != Family::Index =>
                {
                    a.soft
                }
                _ => a.paper,
            };
            c.layer.fill(draw.rc, base, 0);
            match id {
                APPEAR | MENUS => c.nav(draw.rc, state, id, dialog),
                FIRST_DESIGN..=LAST_DESIGN => c.picker(draw.rc, state, id, dialog),
                NEW_FOLDER..=MORE if deck => {
                    c.layer.button(
                        draw.rc,
                        state,
                        Button::Secondary,
                        text,
                        &self.body,
                        &self.icon,
                    );
                    if matches!(id, MOVE | MORE) {
                        let y = state.press.round() as i32;
                        c.text(
                            rect(w - 18, y, w - 6, h + y),
                            "\u{e70d}",
                            &self.sample_icon,
                            if enabled { a.accent } else { a.disabled },
                            DT_CENTER,
                        );
                    }
                }
                NEW_FOLDER..=MORE => {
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
                        let glyph = if id == NEW_FOLDER {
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
                DAY..=NATIVE if self.layout.frosted() => c.mode(draw.rc, state, id, dialog),
                DEFAULT_BG..=GLASS if self.layout.frosted() && self.layout.sidebar() => {
                    c.layer.button(
                        draw.rc,
                        state,
                        Button::Option(indicator()),
                        text,
                        &self.body,
                        &self.icon,
                    );
                }
                DAY..=NATIVE => {
                    let edge = if active {
                        a.blue
                    } else if hot {
                        a.accent
                    } else {
                        a.line
                    };
                    let radius = self.layout.px(c.radius() + squeeze);
                    let mut face = theme::inset(draw.rc, self.layout.px(squeeze));
                    let mut offset = 0;
                    if deck {
                        // A latched key sits lower than its neighbors. Changing
                        // a menu setting moves its entire preview with the cap.
                        let depth = dialog.motion.toggle(id, active, true).value();
                        let travel = (state.press * 3.).max(2. * depth).round() as i32;
                        c.layer.fill(draw.rc, a.muted, radius);
                        offset = travel - 2;
                        face = RECT {
                            top: self.layout.px(travel),
                            bottom: draw.rc.bottom - self.layout.px(3 - travel),
                            ..draw.rc
                        };
                    }
                    if active {
                        c.layer.fill(face, edge, radius);
                        c.layer.fill(
                            theme::inset(face, self.layout.px(2)),
                            a.paper,
                            radius - self.layout.px(2),
                        );
                    } else {
                        c.layer.panel(face, a.paper, edge, radius);
                    }
                    let y = if h >= 58 {
                        c.preview(
                            inset(
                                rect(6, 6 + offset, w - 6, h - 32 + offset),
                                squeeze,
                                squeeze,
                            ),
                            id,
                            dialog.draft.borrow().material,
                        );
                        h - 16
                    } else {
                        h / 2
                    } + offset;
                    let x = w / 2 - 31;
                    let radius = if deck { 2 } else { 8 };
                    c.panel(
                        rect(x - 8, y - 8, x + 8, y + 8),
                        if active { a.blue } else { a.paper },
                        if active { a.blue } else { a.muted },
                        radius,
                    );
                    if active {
                        c.fill(rect(x - 3, y - 3, x + 3, y + 3), a.on_blue, radius.min(3));
                    }
                    c.text(
                        rect(x + 14, y - 14, w - 6, y + 14),
                        text,
                        &self.body,
                        a.ink,
                        DT_LEFT,
                    );
                }
                DEFAULT_BG..=GLASS => {
                    let edge = match (enabled, active, hot) {
                        (true, true, _) => a.blue,
                        (true, false, true) => a.accent,
                        (false, true, _) => a.disabled,
                        _ => a.border,
                    };
                    let thickness = if active { 2 } else { 1 };
                    let body = inset(r, squeeze, squeeze);
                    let inside = inset(body, thickness, thickness);
                    let radius = c.radius().min(7) + squeeze + (impulse * 2.).round() as i32;
                    c.fill(body, edge, radius);
                    let inner = radius - thickness;
                    let ink = match dialog.draft.borrow().mode {
                        Mode::Native => {
                            c.fill(inside, a.soft, inner);
                            a.muted
                        }
                        mode => {
                            let dark = mode == Mode::Custom;
                            let style = if dark { Style::Custom } else { Style::Builtin };
                            let material = MATERIALS[(id - DEFAULT_BG) as usize].0;
                            c.material(inside, inner, style, material);
                            style.face(self.layout.design, material).colors.ink
                        }
                    };
                    let offset = if active { 18 } else { 0 };
                    if active {
                        let x = (w - text.chars().count() as i32 * 14 - offset) / 2;
                        c.text(
                            rect(x, 0, x + 16, h),
                            "\u{e73e}",
                            &self.icon,
                            ink,
                            DT_CENTER,
                        );
                    }
                    c.text(rect(offset, 0, w, h), text, &self.body, ink, DT_CENTER);
                }
                _ => {
                    let kind = match id {
                        SYSTEM..=LARGE | PLAIN..=DARK => Button::Option(indicator()),
                        BADGES | CHECKS | SHOW_LABELS | WALLPAPER_BLUR => {
                            Button::Switch(dialog.motion.toggle(id, active, enabled))
                        }
                        SAVE => Button::Primary,
                        RESET => Button::Link,
                        _ => Button::Secondary,
                    };
                    c.layer
                        .button(draw.rc, state, kind, text, &self.body, &self.icon);
                }
            }
            if state.focused {
                let inverse = id == SAVE
                    || (!(self.layout.frosted() && self.layout.sidebar())
                        && matches!(id, DEFAULT_BG..=GLASS)
                        && dialog.draft.borrow().mode == Mode::Custom);
                c.layer
                    .focus(theme::inset(draw.rc, self.layout.px(squeeze)), inverse);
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
    fn fill(&mut self, r: RECT, color: u32, radius: i32) {
        let r = self.look.layout.scale(r);
        self.layer.fill(r, color, self.look.layout.px(radius));
    }

    fn line(&mut self, left: i32, right: i32, y: i32, color: u32) {
        let mut r = self.look.layout.scale(rect(left, y, right, y + 1));
        r.bottom = r.top + 1;
        self.layer.fill(r, color, 0);
    }

    fn panel(&mut self, r: RECT, fill: u32, edge: u32, radius: i32) {
        self.layer.panel(
            self.look.layout.scale(r),
            fill,
            edge,
            self.look.layout.px(radius),
        );
    }

    fn text(&self, r: RECT, text: &str, font: &Font, color: u32, align: DRAW_TEXT_FORMAT) {
        self.layer
            .text(self.look.layout.scale(r), text, font, color, align);
    }

    fn material(&mut self, area: RECT, radius: i32, style: Style, material: MenuMaterial) {
        if self.texture(area, radius, style, material) {
            return;
        }
        let face = style.face(self.look.layout.design, material);
        self.fill(area, face.colors.paper, radius);
    }

    fn texture(&self, area: RECT, radius: i32, style: Style, material: MenuMaterial) -> bool {
        if material == MenuMaterial::Default {
            return false;
        }
        let r = self.look.layout.scale(area);
        let d = self.look.layout.px(radius * 2);
        let dc = self.layer.image.dc;
        // Each button has its own unclipped DIB. Only clip the menu surface,
        // never the caption or focus rectangle.
        unsafe {
            let region = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, d, d);
            if region.is_invalid() {
                return false;
            }
            let clipped = SelectClipRgn(dc, Some(region)) != RGN_ERROR;
            let _ = DeleteObject(region.into());
            let ok = clipped && presenter::material_preview(dc, r, style, material);
            SelectClipRgn(dc, None);
            ok
        }
    }

    fn label_preview(&mut self, r: RECT, draft: &Preferences) {
        let font = &self.look.label;
        let layout = self.look.layout;
        let dip = |px| (px * 96 + layout.dpi - 1) / layout.dpi;
        let mut size = SIZE::default();
        let text = "项目";
        let mut r = r;
        if self.look.contrast {
            self.fill(r, system(COLOR_WINDOW), 5);
        } else if layout.sidebar() && layout.frosted() {
            let id = DAY
                + MODES
                    .iter()
                    .position(|(mode, _)| *mode == draft.mode)
                    .unwrap_or_default() as i32;
            self.landscape(r, id);
            let height = ((r.bottom - r.top) / 3).min(62);
            let menu = rect(r.left + 4, r.bottom - height - 8, r.right - 4, r.bottom - 8);
            self.menu_sample(menu, id, draft.material);
            r.bottom = menu.top;
        } else {
            self.landscape(r, DAY);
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
            RECT {
                bottom: face.bottom - 2,
                ..face
            },
            0xffcf53,
            3,
        );
        self.fill(
            RECT {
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

    fn preview(&mut self, r: RECT, id: i32, material: MenuMaterial) {
        self.landscape(r, id);
        self.menu_sample(r, id, material);
    }

    fn menu_sample(&mut self, r: RECT, id: i32, material: MenuMaterial) {
        let native = id == NATIVE;
        let width = (r.right - r.left - 14).min(96);
        let space = r.bottom - r.top;
        let height = (space - if space >= 40 { 10 } else { 4 }).min(60);
        let y = (r.top + r.bottom) / 2;
        let x = if self.look.layout.frosted() {
            (r.left + r.right - width) / 2
        } else {
            r.right - width - ((r.right - r.left - width) / 4)
        };
        let menu = rect(x, y - height / 2, x + width, y + height / 2);
        let style = if id == DAY {
            Style::Builtin
        } else {
            Style::Custom
        };
        let face = style.face(self.look.layout.design, material);
        let ink = if native {
            self.fill(menu, system(COLOR_MENU), 0);
            system(COLOR_MENUTEXT)
        } else {
            self.material(menu, (face.radius + 1) / 2, style, material);
            face.colors.ink
        };
        // A compact work area can fit just the submenu row.
        let split = if height >= 30 { y } else { menu.top };
        let selected = rect(x + 3, menu.top + 3, x + width - 3, split);
        if split == y {
            if native {
                self.fill(selected, system(COLOR_HIGHLIGHT), 0);
            } else {
                face.highlight(&mut self.layer, self.look.layout.scale(selected));
            }
        }
        let normal = rect(x + 3, split, x + width - 3, menu.bottom - 3);
        for (band, text, icon) in [(selected, "刷新", "\u{e72c}"), (normal, "新建", "\u{e710}")]
        {
            if band.bottom <= band.top {
                continue;
            }
            if !native {
                self.text(
                    rect(x + 7, band.top, x + 27, band.bottom),
                    icon,
                    &self.look.sample_icon,
                    if band == selected {
                        face.colors.accent
                    } else {
                        face.icon
                    },
                    DT_CENTER,
                );
            }
            let color = match (band == selected, native) {
                (true, true) => system(COLOR_HIGHLIGHTTEXT),
                (true, false) => face.active,
                _ => ink,
            };
            self.text(
                rect(x + 27, band.top, menu.right, band.bottom),
                text,
                &self.look.sample,
                color,
                DT_LEFT,
            );
        }
        self.text(
            rect(menu.right - 20, split, menu.right - 4, normal.bottom),
            "\u{e76c}",
            &self.look.sample_icon,
            ink,
            DT_CENTER,
        );
    }

    fn landscape(&mut self, r: RECT, id: i32) {
        let r = self.look.layout.scale(r);
        let radius = self
            .look
            .layout
            .px(if self.look.layout.frosted() { 11 } else { 5 });
        let stride = self.layer.image.w;
        let pixels = self.layer.image.pixels();
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let [sky, haze, far, middle, near] = if self.layer.colors.frosted() {
            match id {
                DAY => [0x9fd9dd, 0x135069, 0x568b99, 0x35647e, 0x254c67],
                NATIVE => [0xa4d9fc, 0x15497b, 0x6289ad, 0x335e89, 0x243f6a],
                _ => [0x162943, 0x66789d, 0x516d94, 0x304d72, 0x1a3556],
            }
        } else {
            match id {
                DAY => [0x80c5fa, 0xffe6c8, 0x91bfdb, 0x589acb, 0x276db0],
                NATIVE => [0xc9ebff, 0x68bdff, 0x3e9ef3, 0x1d79dc, 0x0753b2],
                _ => [0x16294d, 0xb29aeb, 0x716fbb, 0x435698, 0x223d73],
            }
        };
        // Each ridge is shared by every scanline. Evaluate the curves once per
        // column, not for every pixel during keyboard and hover repaints.
        let frost = self.look.layout.frosted();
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
        let disc = if frost {
            0.
        } else {
            (h as f32 * 0.11).min(w as f32 * 0.06)
        };
        let cx = w as f32 * 0.17;
        let cy = h as f32 * 0.30;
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
                if disc > 0. && id != NATIVE && dx.abs() <= disc + 1.0 && dy.abs() <= disc + 1.0 {
                    let radius = |x: f32, y: f32| (x * x + y * y).sqrt();
                    let mut amount = coverage(disc - radius(dx, dy));
                    if id != DAY {
                        amount =
                            amount.min(coverage(radius(dx - disc * 0.55, dy + disc * 0.36) - disc));
                    }
                    color = mix(color, if id == DAY { 0xfffae5 } else { 0xeef6ff }, amount);
                }
                if x == cut || x == w as usize - cut - 1 {
                    color = mix(row[x], color, alpha);
                }
                row[x] = color;
            }
        }
    }
}
