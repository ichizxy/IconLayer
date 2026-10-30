//! Dock-specific geometry shares the same item rectangles with painting, OLE,
//! full-item input regions, tooltips and scrolling.
use super::box_view::{BoxView, Hit};
use crate::{application::box_session::BoxSession, domain::layout::Rect};
impl BoxView {
    pub fn icon_size(&self, app: &BoxSession) -> i32 {
        self.px(app.presentation.dock.as_ref().map_or_else(
            || app.presentation.view.icon_size(),
            |d| i32::from(d.options.icon_size),
        ))
    }
    pub fn minimum_size(&self, app: &BoxSession) -> (i32, i32) {
        match &app.presentation.dock {
            Some(d) if d.options.vertical() => (self.px(32), self.px(56)),
            Some(_) => (self.px(56), self.px(32)),
            None => (self.px(260).min(2400), self.px(160).min(2000)),
        }
    }
    pub(super) fn dock_viewport(&self, app: &BoxSession) -> Rect {
        let vertical = app
            .presentation
            .dock
            .as_ref()
            .is_some_and(|d| d.options.vertical());
        let (x, y) = if vertical { (8, 32) } else { (32, 8) };
        let tray = self.dock_visible_rect(app);
        Rect {
            x: tray.x + self.px(x),
            y: tray.y + self.px(y),
            width: (tray.width - self.px(x + 8)).max(0),
            height: (tray.height - self.px(y + 8)).max(0),
        }
    }
    pub(super) fn dock_item(&self, app: &BoxSession, slot: usize) -> Rect {
        let viewport = self.viewport(app);
        let vertical = app
            .presentation
            .dock
            .as_ref()
            .is_some_and(|d| d.options.vertical());
        let offset = self.dock_leading_space(app)
            + (slot as f64 * self.stride(app) as f64
                - app.scroll_fraction * self.stride(app) as f64)
                .round() as i32;
        let index = self.first_index(app).saturating_add(slot);
        let extra = self.dock_icon_size_at(app, index) - self.icon_size(app);
        let shift = self.dock_shift(app, index);
        if vertical {
            Rect {
                x: if app.presentation.dock.as_ref().unwrap().options.anchor
                    == crate::domain::dock::DockAnchor::Right
                {
                    viewport.x + viewport.width - self.icon_size(app) - extra
                } else {
                    viewport.x
                },
                y: viewport.y + offset + shift,
                width: self.icon_size(app) + extra,
                height: (self.stride(app)
                    - self.px(i32::from(
                        app.presentation.dock.as_ref().unwrap().options.gap,
                    )))
                .saturating_add(extra)
                .max(1),
            }
        } else {
            Rect {
                x: viewport.x + offset + shift,
                y: if app.presentation.dock.as_ref().unwrap().options.anchor
                    == crate::domain::dock::DockAnchor::Top
                {
                    viewport.y
                } else {
                    viewport.y + viewport.height
                        - (self.icon_size(app)
                            + extra
                            + self.px(
                                if app.presentation.dock.as_ref().unwrap().options.show_names {
                                    app.presentation
                                        .dock
                                        .as_ref()
                                        .unwrap()
                                        .options
                                        .name_height()
                                } else {
                                    0
                                },
                            ))
                },
                width: (self.stride(app)
                    - self.px(i32::from(
                        app.presentation.dock.as_ref().unwrap().options.gap,
                    )))
                .saturating_add(extra)
                .max(1),
                height: self.icon_size(app)
                    + extra
                    + self.px(
                        if app.presentation.dock.as_ref().unwrap().options.show_names {
                            app.presentation
                                .dock
                                .as_ref()
                                .unwrap()
                                .options
                                .name_height()
                        } else {
                            0
                        },
                    ),
            }
        }
    }
    pub(super) fn dock_hit(&self, app: &BoxSession, x: i32, y: i32) -> Hit {
        let dock = app.presentation.dock.as_ref().unwrap();
        let w = app.layout.rect.width;
        let h = self.height(app);
        if if dock.options.vertical() {
            y < self.px(6) || y >= h - self.px(6)
        } else {
            x < self.px(6) || x >= w - self.px(6)
        } {
            return Hit::Resize;
        }
        if if dock.options.vertical() {
            y < self.px(30)
        } else {
            x < self.px(30)
        } {
            return Hit::Title;
        }
        for slot in 0..self.rows(app) {
            let index = self.first_index(app) + slot;
            if index >= app.entry_count() {
                break;
            }
            if self.item_rect(app, slot).contains(x, y) {
                return self.entry_hit(app, index);
            }
        }
        Hit::Blank
    }
}
