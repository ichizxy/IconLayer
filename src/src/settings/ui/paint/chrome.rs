//! Fixed navigation and property furniture around the same native controls.
use super::*;

impl Canvas<'_> {
    pub(super) fn radius(&self) -> i32 {
        self.layer
            .colors
            .design
            .resolve(ui_core::Role::Settings, Default::default())
            .radius
    }

    pub(super) fn frame(&mut self, bounds: RECT) {
        let l = self.look.layout;
        let a = self.layer.colors;
        self.layer
            .fill(bounds, if l.sidebar() { a.paper } else { a.soft }, 0);
        self.layer.fill(
            theme::rect(l.px(l.rail()), 0, bounds.right, l.px(l.tabs())),
            a.paper,
            0,
        );
        if l.sidebar() {
            let rail = native(l.scale(rect(0, 0, l.rail(), l.h)));
            self.layer.mist(rail);
            self.layer.fill(
                theme::rect(rail.right - 1, 0, rail.right, bounds.bottom),
                a.line,
                0,
            );
            self.text(
                rect(24, 0, l.rail(), l.tabs()),
                "设置",
                &self.look.title,
                a.ink,
                DT_LEFT,
            );
            self.line(l.left(), l.w - l.margin(), l.footer(), a.line);
            return;
        }
        self.layer.fill(
            RECT {
                top: l.px(l.footer()),
                ..bounds
            },
            a.paper,
            0,
        );
        self.line(0, l.w, l.footer(), a.line);
    }

    pub(super) fn properties(&mut self) {
        let l = self.look.layout;
        let a = self.layer.colors;
        let card = l.options();
        let field = l.lettering();
        let left = l.left();
        if !l.sidebar() {
            for r in [card, field] {
                self.panel(r, a.paper, a.line, self.radius());
            }
        }
        self.text(l.size_title(), "图标大小", &self.look.body, a.ink, DT_LEFT);
        if l.sidebar() {
            self.line(left, card.right, field.top, a.line);
        } else {
            let y = card.top + l.row();
            self.line(left + 14, card.right - 14, y, a.line);
            self.fill(
                rect(l.w / 2, y + 6, l.w / 2 + 1, card.bottom - 6),
                a.line,
                0,
            );
        }
    }

    pub(super) fn nav(&mut self, r: RECT, state: State, id: i32, dialog: &Dialog) {
        let l = self.look.layout;
        let area = native(l.bounds(id));
        let glyph = if !l.nav_icons() {
            ""
        } else if id == APPEAR {
            "\u{e771}"
        } else if id == THEME {
            "\u{e790}"
        } else {
            "\u{e8fd}"
        };
        let kind = if l.sidebar() {
            Button::SideTab(glyph, dialog.motion.side_indicator(id, area))
        } else {
            Button::Tab(glyph, dialog.motion.indicator(id, area))
        };
        self.layer.button(
            r,
            state,
            kind,
            label(id),
            if glyph.is_empty() {
                &self.look.body
            } else {
                &self.look.heading
            },
            &self.look.icon,
        );
    }

    pub(super) fn mode(&mut self, r: DipRect, state: State, id: i32) {
        let mode = Mode::ALL[(id - DAY) as usize];
        let a = self.layer.colors;
        let edge = if state.checked {
            a.accent
        } else {
            mix(a.border, a.accent, (state.heat * 255.) as u32)
        };
        let shrink = (state.press * 2.).round() as i32;
        let body = inset(r, shrink, shrink);
        let weight = if state.checked { 2 } else { 1 };
        let radius = self.radius().clamp(8, 14);
        self.fill(body, edge, radius);
        self.fill(
            inset(body, weight, weight),
            if state.checked { a.active } else { a.paper },
            radius - weight,
        );

        let height = r.bottom - r.top;
        let footer = (height / 4).clamp(32, 50);
        let preview = DipRect {
            bottom: body.bottom - footer,
            ..inset(body, 6, 6)
        };
        // Each card uses its own scheme, even when another radio is active.
        self.layer.colors = Palette::styled(mode.design(), theme::system_dark(), false);
        self.landscape(preview, mode.fixed_scheme());
        let height = preview.bottom - preview.top;
        if mode == Mode::Native {
            // Four panes are reliable even on builds without the logo glyph.
            let x = preview.left + (preview.right - preview.left) * 17 / 100;
            let y = preview.top + height * 19 / 100;
            let size = (height / 13).clamp(5, 7);
            for left in [x - size, x + 1] {
                for top in [y - size, y + 1] {
                    self.fill(
                        rect(left, top, left + size - 1, top + size - 1),
                        0x1064af,
                        0,
                    );
                }
            }
        }
        // Keep the sun, moon or window clear on short work areas.
        let offset = (height / 4 - 12).max(40 - height / 3);
        self.menu_sample(
            DipRect {
                top: preview.top + offset,
                ..preview
            },
            mode,
        );
        self.layer.colors = a;

        let band = DipRect {
            top: preview.bottom,
            ..body
        };
        let ink = if state.checked { a.accent } else { a.ink };
        self.text(band, label(id), &self.look.heading, ink, DT_CENTER);
        if state.checked {
            self.text(
                DipRect {
                    left: band.right - 32,
                    right: band.right - 6,
                    ..band
                },
                "\u{e73e}",
                &self.look.icon,
                ink,
                DT_CENTER,
            );
        }
    }
}
