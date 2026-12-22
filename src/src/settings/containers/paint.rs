//! Paint the surfaces of real Win32 buttons and trackbars. Hit testing,
//! capture, selected states and keyboard navigation stay with comctl32.
use super::*;
use crate::settings::theme::{self, Button, Canvas, Palette, inset, rgb};

pub(super) struct Look {
    pub scale: Metrics,
    pub form: Form,
    pub font: Font,
    heading: Font,
    pub(super) icon: Font,
    title: Font,
    pub(super) caption: Font,
    chevron: Font,
    pub(super) buffer: theme::Buffer,
    pub contrast: bool,
}

impl Look {
    pub fn new(scale: Metrics) -> AppResult<Self> {
        let typography = scale.design.definition().typography;
        let family = windows::core::HSTRING::from(typography.family);
        let face = windows::core::PCWSTR(family.as_ptr());
        let icons = w!("Segoe MDL2 Assets");
        Ok(Self {
            scale,
            form: scale.project(),
            font: theme::font(scale.px(typography.body), 400, face)?,
            heading: theme::font(scale.px(typography.heading), 600, face)?,
            icon: theme::font(scale.px(16), 400, icons)?,
            title: theme::font(scale.px(typography.title), 600, face)?,
            caption: theme::font(scale.px(typography.caption), 400, face)?,
            chevron: theme::font(scale.px(11), 400, icons)?,
            buffer: theme::Buffer::default(),
            contrast: theme::high_contrast(),
        })
    }

    fn surface(&self, b: &mut Canvas, client: RECT, page: i32) {
        let s = self.scale;
        let a = b.colors;
        let px = |n| s.px(n);
        let (top, bottom) = (px(s.tabs()), px(s.footer()));
        b.fill(client, a.paper, 0);
        let x = px(s.rail());
        if s.side() {
            if a.frosted() {
                b.mist(rect(0, 0, x, client.bottom));
            }
            b.fill(rect(x, 0, x + 1, client.bottom), a.line, 0);
        } else {
            b.fill(rect(0, top, client.right, top + 1), a.line, 0);
        }
        b.fill(rect(x, bottom, client.right, bottom + 1), a.line, 0);
        for r in self.form.dividers(page) {
            b.fill(native(r), a.line, 0);
        }
    }
}

impl Dialog {
    fn paint_sample(&self, dc: HDC, r: RECT) -> AppResult<()> {
        let d = self.look.borrow().scale.px(20);
        unsafe {
            let clip = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, d, d);
            if clip.is_invalid() {
                return self.live.borrow_mut().paint(dc);
            }
            let saved = SaveDC(dc);
            if saved != 0 {
                ExtSelectClipRgn(dc, Some(clip), RGN_AND);
            }
            let _ = DeleteObject(clip.into());
            let result = self.live.borrow_mut().paint(dc);
            if saved != 0 {
                let _ = RestoreDC(dc, saved);
            }
            result
        }
    }

    pub(super) fn colors(&self) -> Palette {
        let look = self.look.borrow();
        Palette::styled(look.scale.design, theme::system_dark(), look.contrast)
    }

    pub(super) fn combo(&self, h: HWND, print: HDC, hot: bool) -> bool {
        let look = self.look.borrow();
        if look.contrast {
            return false;
        }
        let palette = self.colors();
        theme::Combo {
            buffer: &look.buffer,
            dpi: look.scale.dpi,
            palette,
            body: &look.font,
            icon: &look.chevron,
            backdrop: palette.paper,
        }
        .paint(h, print, hot)
    }

    pub(super) fn control_color(&self, dc: HDC, h: HWND) -> Option<HBRUSH> {
        let c = self.widget(unsafe { GetDlgCtrlID(h) })?;
        if !matches!(
            c.kind,
            Kind::Edit(_) | Kind::Text { .. } | Kind::Track { .. }
        ) {
            return None;
        }
        let colors = self.colors();
        let field = if let Kind::Text { target } = c.kind {
            self.child(target)
        } else {
            h
        };
        unsafe {
            SetBkColor(dc, rgb(colors.paper));
            SetTextColor(
                dc,
                rgb(if IsWindowEnabled(field).as_bool() {
                    colors.ink
                } else {
                    colors.disabled
                }),
            );
            SetDCBrushColor(dc, rgb(colors.paper));
            Some(HBRUSH(GetStockObject(DC_BRUSH).0))
        }
    }

    pub(super) fn background(&self, dc: HDC) -> AppResult<()> {
        let look = self.look.borrow();
        let s = look.scale;
        let a = self.colors();
        let mut client = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut client) }.map_err(error)?;
        let issues = self.issues.borrow();
        let focus = unsafe { GetFocus() };
        let fields = || {
            look.form
                .widgets()
                .iter()
                .filter(|c| c.visible(self.page.get()) && matches!(c.kind, Kind::Edit(_)))
        };
        let field = |b: &mut Canvas, c: Widget, mut area: RECT| {
            let h = self.child(c.id);
            let enabled = unsafe { IsWindowEnabled(h) }.as_bool();
            let invalid = issues.contains_key(&c.id);
            if enabled && !invalid {
                let delta = self.motion.impulse(c.id);
                let side = (f64::from(s.px(2)) * delta.abs()).round() as i32;
                area.left += side;
                area.right -= side;
                if delta > 0. {
                    area.bottom -= side;
                } else {
                    area.top += side;
                }
            }
            b.field(area, enabled, h == focus, invalid);
        };
        // A keyboard step animates just the frame surrounding one native EDIT.
        // Do not rerasterize the entire dialog for that clipped invalidation.
        let mut clip = RECT::default();
        unsafe { GetClipBox(dc, &mut clip) };
        let sample = self.sample_area();
        if clip.right > clip.left && clip.bottom > clip.top {
            if let Some(r) = sample
                && clip.left >= r.left
                && clip.top >= r.top
                && clip.right <= r.right
                && clip.bottom <= r.bottom
            {
                return self.paint_sample(dc, r);
            }
            for &c in fields() {
                let r = native(c.focus);
                if clip.left >= r.left
                    && clip.top >= r.top
                    && clip.right <= r.right
                    && clip.bottom <= r.bottom
                {
                    return look.buffer.paint(dc, r, |image| {
                        let mut b = Canvas {
                            image,
                            dpi: s.dpi,
                            colors: a,
                        };
                        let area = rect(0, 0, r.right - r.left, r.bottom - r.top);
                        b.fill(area, a.paper, 0);
                        field(&mut b, c, area);
                    });
                }
            }
        }
        let mut result = Ok(());
        look.buffer.paint(dc, client, |image| {
            let mut b = Canvas {
                image,
                dpi: s.dpi,
                colors: a,
            };
            look.surface(&mut b, client, self.page.get());
            if let Some(r) = sample {
                result = self.paint_sample(b.image.dc, r);
            }
            let dock = self
                .current()
                .panel(self.panel)
                .is_some_and(|p| p.style.layout == Layout::Dock);
            b.text(
                native(look.form.title),
                if dock { "Dock" } else { "收纳盒" },
                &look.title,
                a.ink,
                DT_LEFT,
            );
            for &c in fields() {
                if let Kind::Edit(Field::Number(field)) = c.kind
                    && focus == self.child(c.id)
                {
                    let r = native(look.form.title);
                    b.text(
                        RECT {
                            left: s.px(126),
                            ..r
                        },
                        &field.range_hint(),
                        &look.font,
                        a.muted,
                        DT_RIGHT,
                    );
                }
                field(&mut b, c, native(c.focus));
            }
            if let Some(error) = issues.values().next() {
                b.text(native(look.form.error), error, &look.font, a.error, DT_LEFT);
            }
        })?;
        result
    }

    pub(super) fn custom(&self, d: &NMCUSTOMDRAW) -> bool {
        let look = self.look.borrow();
        if d.hdr.idFrom == frame::CLOSE as usize {
            return frame::paint(d, &look.buffer, &self.motion, look.scale.dpi, self.colors());
        }
        if look.contrast {
            return false;
        }
        let Some(c) = self.widget(d.hdr.idFrom as _) else {
            return false;
        };
        if matches!(c.kind, Kind::Screen | Kind::Text { .. } | Kind::Edit(_)) {
            return false;
        }
        let s = look.scale;
        let px = |v| s.px(v);
        let a = self.colors();
        let h = d.hdr.hwndFrom;
        // A trackbar's PREPAINT need not report a valid rc (including
        // WM_PRINTCLIENT); its thumb and channel are client-relative.
        let mut r = RECT::default();
        if unsafe { GetClientRect(h, &mut r) }.is_err() {
            return false;
        }
        let x = (r.left + r.right) / 2;
        let y = (r.top + r.bottom) / 2;
        let chosen = matches!(
            c.kind,
            Kind::Tab | Kind::Shape | Kind::Radio { .. } | Kind::Switch(_)
        ) && send(h, BM_GETCHECK, 0, 0) != 0;
        look.buffer
            .paint(d.hdc, r, |image| {
                let mut b = Canvas {
                    image,
                    dpi: s.dpi,
                    colors: a,
                };
                if a.frosted() && s.side() && matches!(c.kind, Kind::Tab | Kind::Reset) {
                    b.mist(rect(
                        -c.area.left,
                        -c.area.top,
                        px(s.rail()) - c.area.left,
                        px(s.h) - c.area.top,
                    ));
                } else {
                    b.fill(r, a.paper, 0);
                }
                if matches!(c.kind, Kind::Track { .. }) {
                    let state = b.slider(r, d, &self.motion);
                    if state.focused {
                        b.focus(r, false);
                    }
                    return;
                }
                let state = self.motion.button(d, chosen);
                match c.kind {
                    Kind::Color { field, color, .. } => {
                        let ws = self.current();
                        let selected = ws
                            .panel(self.panel)
                            .is_some_and(|p| field.get(p.style) == color);
                        let size =
                            px(15).min(x).min(y) - (state.press * f64::from(px(2))).round() as i32;
                        let (dot, radius) = (rect(x - size, y - size, x + size, y + size), size);
                        if selected || state.hot {
                            b.fill(dot, if selected { a.accent } else { a.muted }, radius);
                        }
                        b.panel(inset(dot, px(3)), color, a.border, radius);
                    }
                    _ => {
                        let (kind, font) = match c.kind {
                            Kind::Tab => {
                                let glyphs: [&str; PAGE_COUNT] =
                                    ["\u{e80a}", "\u{e790}", "\u{e8d2}", "\u{e768}", "\u{e962}"];
                                let glyph = if s.w >= 480 {
                                    glyphs[(c.id - PAGE) as usize]
                                } else {
                                    ""
                                };
                                let kind = if s.side() {
                                    Button::SideTab(
                                        glyph,
                                        self.motion.side_indicator(c.id, native(c.area)),
                                    )
                                } else {
                                    Button::Tab(glyph, self.motion.indicator(c.id, native(c.area)))
                                };
                                (kind, &look.heading)
                            }
                            Kind::Switch(_) => (
                                Button::Switch(self.motion.toggle(c.id, chosen, state.enabled)),
                                &look.font,
                            ),
                            Kind::Shape | Kind::Radio { .. } => (
                                Button::Option(self.motion.indicator(c.id, native(c.area))),
                                &look.font,
                            ),
                            Kind::Save => (Button::Primary, &look.font),
                            Kind::Reset => (Button::Link, &look.font),
                            _ => (Button::Secondary, &look.font),
                        };
                        b.button(r, state, kind, c.label, font, &look.icon);
                    }
                }
                if state.focused {
                    let pad = (state.press * f64::from(px(2))).round() as i32;
                    b.focus(inset(r, pad), c.kind == Kind::Save);
                }
            })
            .is_ok()
    }
}
