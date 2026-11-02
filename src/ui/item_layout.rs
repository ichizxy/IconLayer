use super::box_view::BoxView;
use crate::{
    application::box_session::BoxSession,
    domain::{layout::Rect, presentation::ViewMode},
};

impl BoxView {
    pub fn columns(&self, app: &BoxSession) -> usize {
        if app.presentation.dock.is_some() {
            return 1;
        }
        if !app.presentation.view.grid() && app.presentation.desktop.is_none() {
            return 1;
        }
        (self.viewport(app).width / self.px(app.presentation.view.icon_size() + 48).max(1)).max(1)
            as usize
    }
    pub fn stride(&self, app: &BoxSession) -> i32 {
        if let Some(dock) = &app.presentation.dock {
            return self.px(dock.options.cell()).max(1);
        }
        self.px(match app.presentation.view {
            ViewMode::List => 64,
            ViewMode::Details => 40,
            mode => mode.icon_size() + 52,
        })
        .max(1)
    }
    pub fn first_index(&self, app: &BoxSession) -> usize {
        if app.presentation.free_active() {
            return 0;
        }
        if app.presentation.desktop.is_some() {
            return 0;
        }
        app.scroll.saturating_mul(self.columns(app))
    }
    /// Number of potentially visible items, including partially clipped rows.
    pub fn rows(&self, app: &BoxSession) -> usize {
        if app.presentation.free_active() {
            return if app.layout.collapsed && !self.titleless(app) {
                0
            } else {
                app.entry_count()
            };
        }
        if let Some(dock) = &app.presentation.dock {
            let viewport = self.viewport(app);
            let length = if dock.options.vertical() {
                viewport.height
            } else {
                viewport.width
            };
            return (length as f64 / self.stride(app) as f64 + app.scroll_fraction)
                .ceil()
                .max(0.0) as usize;
        }
        if app.presentation.desktop.is_some() {
            return app.entry_count();
        }
        if app.layout.collapsed && !self.titleless(app) {
            return 0;
        }
        ((self.viewport(app).height as f64 / self.stride(app) as f64 + app.scroll_fraction).ceil()
            as usize)
            .saturating_mul(self.columns(app))
    }
    pub fn maximum_scroll(&self, app: &BoxSession) -> f64 {
        if app.presentation.free_active() {
            let bottom = (0..app.entry_count())
                .map(|i| self.free_origin(app, i).1 + self.stride(app))
                .max()
                .unwrap_or(0);
            return ((bottom - self.viewport(app).height).max(0) as f64 / self.stride(app) as f64)
                .max(0.);
        }
        if let Some(dock) = &app.presentation.dock {
            let viewport = self.viewport(app);
            let length = if dock.options.vertical() {
                viewport.height
            } else {
                viewport.width
            };
            return (app.entry_count() as f64 - length as f64 / self.stride(app) as f64).max(0.0);
        }
        if let Some(desktop) = &app.presentation.desktop {
            if app.desktop_grid_active() {
                let bottom = desktop
                    .positions
                    .iter()
                    .map(|p| self.px(p.y) + self.stride(app))
                    .max()
                    .unwrap_or(0);
                return (f64::from((bottom - self.viewport(app).height).max(0))
                    / f64::from(self.stride(app)))
                .max(0.);
            }
            return 0.0;
        }
        let rows = app.entry_count().div_ceil(self.columns(app));
        ((rows as f64 * self.stride(app) as f64
            - self.px(8) as f64
            - self.viewport(app).height as f64)
            / self.stride(app) as f64)
            .max(0.0)
    }
    pub fn item_bounds(&self, app: &BoxSession, slot: usize) -> Rect {
        if app.presentation.free_active() {
            let viewport = self.viewport(app);
            let (x, y) = self.free_origin(app, slot);
            return Rect {
                x: viewport.x + x,
                y: viewport.y + y
                    - (app.scroll_position() * self.stride(app) as f64).round() as i32,
                width: self
                    .px(app.presentation.view.icon_size() + 48)
                    .min(viewport.width)
                    .max(1),
                height: self.stride(app) - self.px(8),
            };
        }
        if app.presentation.dock.is_some() {
            return self.dock_item(app, slot);
        }
        if let Some(desktop) = &app.presentation.desktop {
            let viewport = self.viewport(app);
            let width = self.px(app.presentation.view.icon_size() + 48).max(1);
            let height = self.px(app.presentation.view.icon_size() + 52).max(1);
            let columns = (viewport.width / width).max(1);
            let position = app.items.get(slot).and_then(|item| {
                app.free_preview
                    .as_ref()
                    .and_then(|preview| preview.iter().find(|p| p.target == item.target))
                    .or_else(|| desktop.positions.iter().find(|p| p.target == item.target))
            });
            let x = position.map_or(slot as i32 % columns * width, |p| self.px(p.x));
            let y = position.map_or(slot as i32 / columns * height, |p| self.px(p.y));
            return Rect {
                x: viewport.x + x.clamp(0, (viewport.width - width).max(0)),
                y: if app.desktop_grid_active() {
                    viewport.y + y - (app.scroll_position() * f64::from(height)).round() as i32
                } else {
                    y.clamp(0, (app.layout.rect.height - height).max(0))
                },
                width: width.min(viewport.width),
                height: height.min(viewport.height),
            };
        }

        let columns = self.columns(app);
        let viewport = self.viewport(app);
        let width = viewport.width / columns as i32;
        Rect {
            x: viewport.x + (slot % columns) as i32 * width,
            y: viewport.y + (slot / columns) as i32 * self.stride(app)
                - (app.scroll_fraction * self.stride(app) as f64).round() as i32,
            width: if app.presentation.view.grid() || app.presentation.desktop.is_some() {
                width - self.px(4)
            } else {
                width
            },
            height: self.stride(app) - self.px(8),
        }
    }
    /// Physical position relative to the content origin, before scrolling.
    pub fn free_origin(&self, app: &BoxSession, slot: usize) -> (i32, i32) {
        let position = app.items.get(slot).and_then(|item| {
            app.free_preview
                .as_ref()
                .and_then(|p| p.iter().find(|p| p.target == item.target))
                .or_else(|| {
                    app.presentation
                        .free
                        .positions
                        .iter()
                        .find(|p| p.target == item.target)
                })
        });
        let columns = self.columns(app).max(1);
        let origin = position.map_or(
            (
                (slot % columns) as i32 * self.px(app.presentation.view.icon_size() + 48),
                (slot / columns) as i32 * self.stride(app),
            ),
            |p| (self.px(p.x), self.px(p.y)),
        );
        (
            origin.0.clamp(
                0,
                (self.viewport(app).width - self.px(app.presentation.view.icon_size() + 48)).max(0),
            ),
            origin.1,
        )
    }
    pub fn item_rect(&self, app: &BoxSession, slot: usize) -> Rect {
        self.item_bounds(app, slot).intersection(self.viewport(app))
    }
    pub fn icon_rect(&self, app: &BoxSession, slot: usize) -> Rect {
        let item = self.item_bounds(app, slot);
        let size = if app.presentation.dock.is_some() {
            self.dock_icon_size_at(app, self.first_index(app) + slot)
        } else {
            self.icon_size(app)
        };
        if app.presentation.dock.is_some() {
            return Rect {
                x: item.x + (item.width - size) / 2,
                y: item.y,
                width: size,
                height: size,
            };
        }
        Rect {
            x: if app.presentation.view.grid() || app.presentation.desktop.is_some() {
                item.x + (item.width - size) / 2
            } else {
                item.x + self.px(6)
            },
            y: item.y
                + if app.presentation.view == ViewMode::Details {
                    self.px(4)
                } else {
                    self.px(8)
                },
            width: size,
            height: size,
        }
    }
    pub fn label_rect(&self, app: &BoxSession, slot: usize) -> Rect {
        let item = self.item_bounds(app, slot);
        let icon = self.icon_rect(app, slot);
        if let Some(dock) = &app.presentation.dock {
            return Rect {
                x: item.x,
                y: icon.y + icon.height + self.px(2),
                width: item.width,
                height: if dock.options.show_names {
                    self.px(i32::from(dock.options.name_size) + 12)
                } else {
                    0
                },
            };
        }
        if app.presentation.view.grid() || app.presentation.desktop.is_some() {
            Rect {
                x: item.x + self.px(2),
                y: icon.y + icon.height + self.px(4),
                width: (item.width - self.px(4)).max(0),
                height: self.px(28),
            }
        } else {
            let x = icon.x + icon.width + self.px(6);
            Rect {
                x,
                y: item.y
                    + if app.presentation.view == ViewMode::Details {
                        self.px(5)
                    } else {
                        self.px(16)
                    },
                width: (item.x + item.width - x - self.px(4)).max(0),
                height: self.px(26),
            }
        }
    }
}
