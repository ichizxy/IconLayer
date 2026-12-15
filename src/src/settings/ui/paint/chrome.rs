//! Fixed navigation and property furniture around the same native controls.
use super::*;
use ui_core::Family;

impl Canvas<'_> {
    pub(super) fn radius(&self) -> i32 {
        self.layer
            .colors
            .design
            .resolve(ui_core::Role::Settings, Default::default())
            .radius
    }

    pub(super) fn frame(&mut self, bounds: RECT, menus: bool) {
        let l = self.look.layout;
        let a = self.layer.colors;
        let header = self.look.header();
        self.layer
            .fill(bounds, if l.sidebar() { a.paper } else { a.soft }, 0);
        self.layer.fill(
            theme::rect(l.px(l.rail()), 0, bounds.right, l.px(l.tabs())),
            header.paper,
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
            self.layer.fill(
                theme::rect(rail.right, 0, rail.right + 1, bounds.bottom),
                if a.contrast { a.paper } else { 0xffffff },
                0,
            );
            self.text(
                rect(24, 0, l.rail(), l.tabs()),
                "设置",
                &self.look.title,
                a.ink,
                DT_LEFT,
            );
            if menus || !l.inline_heading() {
                self.text(
                    rect(l.left(), 0, l.at(FIRST_DESIGN).left, l.tabs()),
                    "界面主题",
                    &self.look.body,
                    header.ink,
                    DT_LEFT,
                );
            }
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
        let title = |r, text| self.text(r, text, &self.look.heading, a.ink, DT_LEFT);
        if l.inline_heading() {
            self.text(
                rect(left, 0, l.at(FIRST_DESIGN).left, l.tabs()),
                "菜单风格",
                &self.look.heading,
                self.look.header().ink,
                DT_LEFT,
            );
        } else if l.heading() >= 20 {
            title(
                rect(left, l.tabs(), card.right, l.tabs() + l.heading()),
                "菜单风格",
            );
        }
        if l.heading() >= 20 {
            title(
                rect(left, card.top - l.heading(), card.right, card.top),
                "桌面图标",
            );
        }
        let bg = l.at(DEFAULT_BG);
        self.text(
            rect(left, bg.top, bg.left, bg.bottom),
            "材质",
            &self.look.body,
            a.ink,
            DT_LEFT,
        );
        if !l.sidebar() {
            for r in [card, field] {
                self.panel(r, a.paper, a.line, self.radius());
            }
        }
        self.text(l.size_title(), "图标大小", &self.look.body, a.ink, DT_LEFT);
        let mode = l.at(DAY);
        self.text(
            rect(left, mode.top, mode.left, mode.bottom),
            "模式",
            &self.look.body,
            a.ink,
            DT_LEFT,
        );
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

    pub(super) fn mode(&mut self, r: RECT, s: State, id: i32, dialog: &Dialog) {
        let l = self.look.layout;
        let mark = dialog.motion.indicator(id, native(l.bounds(id)));
        let a = self.layer.colors;
        let text = if r.right < l.px(94) {
            label(id).trim_end_matches("模式")
        } else {
            label(id)
        };
        let ink = if s.checked { a.accent } else { a.ink };
        self.layer.button(
            r,
            s,
            Button::Option(mark),
            "",
            &self.look.body,
            &self.look.icon,
        );
        let left = (r.right - l.px(22 + BODY_DIP * text.chars().count() as i32)) / 2;
        if id == NATIVE {
            // A four-pane window, including on Windows builds whose
            // Segoe MDL2 font does not ship the Windows glyph.
            let y = r.bottom / 2;
            let pane = l.px(6);
            for dx in [1, 9] {
                for dy in [-7_i32, 1] {
                    let x = left + l.px(dx);
                    let y = y + l.px(dy.abs()) * dy.signum();
                    self.layer
                        .fill(theme::rect(x, y, x + pane, y + pane), ink, 0);
                }
            }
        } else {
            self.layer.text(
                RECT {
                    left,
                    right: left + l.px(17),
                    ..r
                },
                if id == DAY { "\u{e706}" } else { "\u{e708}" },
                &self.look.icon,
                ink,
                DT_CENTER,
            );
        }
        self.layer.text(
            RECT {
                left: l.px(22),
                ..r
            },
            text,
            &self.look.body,
            ink,
            DT_CENTER,
        );
    }

    // The native radio retains its full name even when its glyph cannot fit.
    pub(super) fn picker(&mut self, r: RECT, state: State, id: i32, dialog: &Dialog) {
        let l = self.look.layout;
        let a = self.layer.colors;
        let area = native(l.bounds(id));
        let lens = dialog.motion.indicator(id, area);
        let icon = l.picker_icon(id);
        let text = label(id);
        self.layer.button(
            r,
            state,
            Button::Option(lens),
            if icon.is_some() { "" } else { text },
            &self.look.body,
            &self.look.icon,
        );
        let Some(icon) = icon else { return };
        let ink = if state.checked { a.accent } else { a.ink };
        let (x, y) = (icon.x, icon.y);
        let mut bar = |left, top, right, bottom, radius| {
            self.fill(rect(x + left, y + top, x + right, y + bottom), ink, radius);
        };
        let design = Design::ALL[(id - FIRST_DESIGN) as usize];
        let material = design
            .resolve(ui_core::Role::Settings, Default::default())
            .material;
        if matches!(material, ui_core::Material::Polished { .. }) {
            bar(0, -3, 10, 7, 5);
            bar(9, -7, 15, -1, 3);
        } else if material.is_glass() {
            for i in 0..3 {
                bar(i * 3, -6 + i * 4, 9 + i * 3, -3 + i * 4, 1);
            }
        } else {
            match design.family() {
                Family::Island => {
                    bar(1, -5, 13, 0, 3);
                    bar(0, 3, 14, 5, 1);
                }
                Family::Deck => {
                    for (x, handle) in [(1, -2), (6, 2), (11, -3)] {
                        bar(x, -6, x + 1, 6, 0);
                        bar(x - 1, handle - 1, x + 2, handle + 2, 0);
                    }
                }
                Family::Index => {
                    bar(0, -5, 3, 5, 0);
                    for y in [-5, -1, 3] {
                        bar(5, y, 14, y + 2, 0);
                    }
                }
            }
        }
        self.layer.text(
            RECT {
                left: l.px(icon.text_left),
                ..r
            },
            text,
            &self.look.body,
            ink,
            DT_LEFT,
        );
    }
}
