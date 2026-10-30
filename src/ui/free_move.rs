//! A transient box-local move. Only finish produces a persistent edit.
use super::box_view::BoxView;
use crate::{
    application::{box_session::BoxSession, workspace::DisplayEdit},
    domain::{catalog::ItemTarget, desktop_surface::DesktopPosition, free_layout::FreeLayout},
};

pub struct FreeMove {
    expected: FreeLayout,
    initial: Vec<DesktopPosition>,
    entries: Vec<ItemTarget>,
    start: (i32, i32),
    scale: f32,
}
impl FreeMove {
    pub fn begin(
        app: &mut BoxSession,
        view: &BoxView,
        targets: &[ItemTarget],
        start: (i32, i32),
    ) -> Option<Self> {
        if !app.presentation.free_active()
            || app.presentation.locked
            || targets.is_empty()
            || !view.scale.is_finite()
            || view.scale <= 0.
        {
            return None;
        }
        let initial: Option<Vec<_>> = targets
            .iter()
            .map(|target| {
                let slot = app.items.iter().position(|i| &i.target == target)?;
                let (x, y) = view.free_origin(app, slot);
                Some(DesktopPosition {
                    target: target.clone(),
                    x: (x as f32 / view.scale).round() as i32,
                    y: (y as f32 / view.scale).round() as i32,
                })
            })
            .collect();
        let initial = initial?;
        app.free_preview = Some(initial.clone());
        Some(Self {
            expected: app.presentation.free.clone(),
            initial,
            entries: app.items.iter().map(|i| i.target.clone()).collect(),
            start,
            scale: view.scale,
        })
    }
    fn valid(&self, app: &BoxSession, view: &BoxView) -> bool {
        app.free_preview.is_some()
            && app.presentation.free_active()
            && !app.presentation.locked
            && app.presentation.free == self.expected
            && view.scale == self.scale
            && app.items.iter().map(|i| &i.target).eq(self.entries.iter())
    }
    pub fn update(&self, app: &mut BoxSession, view: &BoxView, point: (i32, i32)) -> bool {
        if !self.valid(app, view) {
            app.free_preview = None;
            return false;
        }
        let dx = ((point.0 as f64 - self.start.0 as f64) / f64::from(self.scale)).round() as i32;
        let dy = ((point.1 as f64 - self.start.1 as f64) / f64::from(self.scale)).round() as i32;
        let min_x = self.initial.iter().map(|p| p.x).min().unwrap_or(0);
        let min_y = self.initial.iter().map(|p| p.y).min().unwrap_or(0);
        let max_x = self.initial.iter().map(|p| p.x).max().unwrap_or(0);
        let max_y = self.initial.iter().map(|p| p.y).max().unwrap_or(0);
        let right = ((view.viewport(app).width - view.px(app.presentation.view.icon_size() + 48))
            .max(0) as f32
            / self.scale)
            .floor() as i32;
        let dx = dx.clamp(-min_x, (right - max_x).max(-min_x).min(65536 - max_x));
        let dy = dy.clamp(-min_y, 65536 - max_y);
        app.free_preview = Some(
            self.initial
                .iter()
                .map(|p| DesktopPosition {
                    x: p.x + dx,
                    y: p.y + dy,
                    ..p.clone()
                })
                .collect(),
        );
        true
    }
    pub fn finish(self, app: &mut BoxSession, view: &BoxView) -> Option<DisplayEdit> {
        let valid = self.valid(app, view);
        let positions = app.free_preview.take()?;
        (valid && positions != self.initial).then_some(DisplayEdit::Place {
            expected: self.expected,
            positions,
        })
    }
    pub fn cancel(app: &mut BoxSession) {
        app.free_preview = None;
    }
}
