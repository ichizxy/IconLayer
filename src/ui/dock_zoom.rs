//! Packed magnification geometry; the focus's base center stays stable while
//! neighbors grow and displace. Drawing, input and OLE use these same bounds.
use super::box_view::{BoxView, Hit};
use crate::{
    application::box_session::BoxSession,
    domain::{dock::DockAnchor, layout::Rect},
};
impl BoxView {
    pub(super) fn dock_leading_space(&self, app: &BoxSession) -> i32 {
        let viewport = self.viewport(app);
        let vertical = app.presentation.dock.as_ref().unwrap().options.vertical();
        let length = if vertical {
            viewport.height
        } else {
            viewport.width
        };
        ((i64::from(length) - app.entry_count().min(32768) as i64 * i64::from(self.stride(app)))
            .max(0)
            / 2) as i32
    }
    pub(super) fn dock_icon_size_at(&self, app: &BoxSession, index: usize) -> i32 {
        let options = &app.presentation.dock.as_ref().unwrap().options;
        let base = f64::from(self.px(i32::from(options.icon_size)));
        if !options.zoom
            || !app.dock_hover.focus.is_finite()
            || !app.dock_hover.strength.is_finite()
        {
            return base as i32;
        }
        let distance = (index as f64 - app.dock_hover.focus).abs() * f64::from(options.cell());
        let influence =
            (1.0 - distance / f64::from(options.influence_radius.max(1))).clamp(0.0, 1.0);
        let influence = influence * influence * (3.0 - 2.0 * influence);
        (base
            * (1.0
                + (f64::from(options.zoom_percent.clamp(100, 400)) / 100.0 - 1.0)
                    * influence
                    * app.dock_hover.strength.clamp(0.0, 1.0)))
        .round()
        .max(1.0) as i32
    }
    fn dock_extra_before(&self, app: &BoxSession, index: usize) -> i32 {
        let options = &app.presentation.dock.as_ref().unwrap().options;
        if !options.zoom || app.dock_hover.strength <= 0.0 || !app.dock_hover.focus.is_finite() {
            return 0;
        }
        let reach = f64::from(options.influence_radius) / f64::from(options.cell().max(1));
        let start = (app.dock_hover.focus - reach).floor().max(0.0) as usize;
        let end = ((app.dock_hover.focus + reach).ceil().max(0.0) as usize)
            .saturating_add(1)
            .min(index)
            .min(app.entry_count());
        (start..end)
            .map(|i| self.dock_icon_size_at(app, i) - self.icon_size(app))
            .sum()
    }
    pub(super) fn dock_shift(&self, app: &BoxSession, index: usize) -> i32 {
        if !app.presentation.dock.as_ref().unwrap().options.zoom
            || !app.dock_hover.strength.is_finite()
            || app.dock_hover.strength <= 0.0
        {
            return 0;
        }
        let focus = app
            .dock_hover
            .focus
            .clamp(0.0, app.entry_count().saturating_sub(1) as f64);
        if !focus.is_finite() {
            return 0;
        }
        let low = focus.floor() as usize;
        let fraction = focus - low as f64;
        let center_extra = |i| {
            f64::from(self.dock_extra_before(app, i))
                + f64::from(self.dock_icon_size_at(app, i) - self.icon_size(app)) / 2.0
        };
        let reference = center_extra(low) * (1.0 - fraction)
            + center_extra((low + 1).min(app.entry_count().saturating_sub(1))) * fraction;
        let viewport = self.viewport(app);
        let options = &app.presentation.dock.as_ref().unwrap().options;
        let (start, length) = if options.vertical() {
            (viewport.y, viewport.height)
        } else {
            (viewport.x, viewport.width)
        };
        let base = f64::from(start + self.dock_leading_space(app))
            + (focus - self.first_index(app) as f64 - app.scroll_fraction)
                * f64::from(self.stride(app))
            + f64::from(self.stride(app) - self.px(i32::from(options.gap))) / 2.0;
        let half = f64::from(
            self.stride(app) - self.px(i32::from(options.gap)) + self.dock_icon_size_at(app, low)
                - self.icon_size(app),
        ) / 2.0;
        let centered = if half * 2.0 >= f64::from(length) {
            f64::from(start) + f64::from(length) / 2.0
        } else {
            base.clamp(f64::from(start) + half, f64::from(start + length) - half)
        };
        (f64::from(self.dock_extra_before(app, index)) - reference + centered - base).round() as i32
    }
    pub fn dock_visible_rect(&self, app: &BoxSession) -> Rect {
        let options = &app.presentation.dock.as_ref().unwrap().options;
        let nearest = if app.dock_hover.focus.is_finite() {
            app.dock_hover
                .focus
                .round()
                .clamp(0.0, app.entry_count().saturating_sub(1) as f64) as usize
        } else {
            0
        };
        let icon = if app.entry_count() == 0 {
            self.icon_size(app)
        } else {
            self.dock_icon_size_at(app, nearest)
        };
        let cross = self.px(options.cross()) + icon - self.icon_size(app);
        let mut rect = Rect {
            x: 0,
            y: 0,
            width: app.layout.rect.width,
            height: self.height(app),
        };
        if options.vertical() {
            rect.width = cross.clamp(1, rect.width.max(1));
            if options.anchor == DockAnchor::Right {
                rect.x = app.layout.rect.width - rect.width;
            }
        } else {
            rect.height = cross.clamp(1, rect.height.max(1));
            if options.anchor != DockAnchor::Top {
                rect.y = self.height(app) - rect.height;
            }
        }
        rect
    }
    pub fn dock_focus_at(&self, app: &BoxSession, x: i32, y: i32) -> Option<f64> {
        let Hit::Item(index) = self.hit(app, x, y) else {
            return None;
        };
        let vertical = app.presentation.dock.as_ref()?.options.vertical();
        let slot = index.checked_sub(self.first_index(app))?;
        let rect = self.item_bounds(app, slot);
        let (pointer, center, length) = if vertical {
            (y, rect.y + rect.height / 2, rect.height)
        } else {
            (x, rect.x + rect.width / 2, rect.width)
        };
        Some(
            (index as f64 + f64::from(pointer - center) / f64::from(length.max(1)))
                .clamp(0.0, app.entry_count().saturating_sub(1) as f64),
        )
    }
    pub fn dock_interactive_rects(&self, app: &BoxSession) -> Vec<Rect> {
        let tray = self.dock_visible_rect(app);
        if !app.layout.pass_blank {
            return vec![tray];
        }
        let vertical = app.presentation.dock.as_ref().unwrap().options.vertical();
        let mut rects = if vertical {
            vec![
                Rect {
                    height: self.px(30),
                    ..tray
                },
                Rect {
                    y: tray.y + tray.height - self.px(6),
                    height: self.px(6),
                    ..tray
                },
            ]
        } else {
            vec![
                Rect {
                    width: self.px(30),
                    ..tray
                },
                Rect {
                    x: tray.x + tray.width - self.px(6),
                    width: self.px(6),
                    ..tray
                },
            ]
        };
        for slot in 0..self
            .rows(app)
            .min(app.entry_count().saturating_sub(self.first_index(app)))
        {
            rects.push(self.item_rect(app, slot));
        }
        rects
    }
    pub fn dock_spans(&self, app: &BoxSession, y: i32, rects: &[Rect]) -> Vec<(i32, i32)> {
        let Some((left, right)) = self.visible_span(app, y) else {
            return Vec::new();
        };
        let mut spans: Vec<_> = rects
            .iter()
            .filter(|r| y >= r.y && y < r.y + r.height)
            .map(|r| (r.x.max(left), (r.x + r.width).min(right)))
            .filter(|(a, b)| a < b)
            .collect();
        spans.sort_unstable();
        let mut merged: Vec<(i32, i32)> = Vec::new();
        for (a, b) in spans {
            if let Some(last) = merged.last_mut().filter(|last| a <= last.1) {
                last.1 = last.1.max(b);
            } else {
                merged.push((a, b));
            }
        }
        merged
    }
}
