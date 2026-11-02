use crate::application::box_session::BoxSession;
use crate::domain::layout::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Outside,
    Blank,
    Title,
    Collapse,
    Close,
    Resize,
    Item(usize),
    Folder(u64),
    Status,
}

pub struct BoxView {
    pub scale: f32,
}

pub struct Marquee {
    pub origin: (i32, i32),
    pub baseline: Vec<usize>,
}
impl Marquee {
    pub fn update(&self, view: &BoxView, app: &mut BoxSession, x: i32, y: i32) {
        let x = x.clamp(0, app.layout.rect.width);
        let y = y.clamp(view.viewport(app).y.min(view.height(app)), view.height(app));
        let rect = Rect {
            x: self.origin.0.min(x),
            y: self.origin.1.min(y),
            width: (self.origin.0 - x).abs(),
            height: (self.origin.1 - y).abs(),
        };
        app.selection_box = Some(rect);
        app.selected.clone_from(&self.baseline);
        for row in 0..view.rows(app) {
            let index = view.first_index(app) + row;
            if index < app.items.len()
                && view.marquee_hits(app, row, rect)
                && !app.selected.contains(&index)
            {
                app.selected.push(index);
            }
        }
    }
}

impl BoxView {
    fn marquee_hits(&self, app: &BoxSession, slot: usize, marquee: Rect) -> bool {
        let area = self.item_rect(app, slot).intersection(marquee);
        if area.width <= 0 || area.height <= 0 {
            return false;
        }
        if !app.presentation.free_active() {
            return true;
        }
        self.uncovered(app, slot, area)
    }
    pub(crate) fn uncovered(&self, app: &BoxSession, slot: usize, area: Rect) -> bool {
        let mut visible = vec![area];
        // Items are painted in slot order and hit in reverse order. Subtract
        // higher items so an overlapping marquee cannot select a covered item.
        for above in slot + 1..app.entry_count() {
            let cover = self.item_bounds(app, above);
            let mut next = Vec::new();
            for r in visible {
                let cut = r.intersection(cover);
                if cut.width <= 0 || cut.height <= 0 {
                    next.push(r);
                    continue;
                }
                for part in [
                    Rect {
                        height: cut.y - r.y,
                        ..r
                    },
                    Rect {
                        y: cut.y + cut.height,
                        height: r.y + r.height - cut.y - cut.height,
                        ..r
                    },
                    Rect {
                        x: r.x,
                        y: cut.y,
                        width: cut.x - r.x,
                        height: cut.height,
                    },
                    Rect {
                        x: cut.x + cut.width,
                        y: cut.y,
                        width: r.x + r.width - cut.x - cut.width,
                        height: cut.height,
                    },
                ] {
                    if part.width > 0 && part.height > 0 {
                        next.push(part);
                    }
                }
            }
            visible = next;
            if visible.is_empty() {
                return false;
            }
        }
        true
    }
    pub(super) fn entry_hit(&self, app: &BoxSession, index: usize) -> Hit {
        app.folder_at(index)
            .map_or(Hit::Item(index), |f| Hit::Folder(f.id))
    }
    pub fn px(&self, value: i32) -> i32 {
        (value as f32 * self.scale).round() as i32
    }
    pub fn height(&self, app: &BoxSession) -> i32 {
        if app.layout.collapsed && !self.titleless(app) && app.presentation.dock.is_none() {
            self.px(crate::domain::layout::COLLAPSED_LOGICAL_HEIGHT)
        } else {
            app.layout.rect.height
        }
    }
    pub fn viewport(&self, app: &BoxSession) -> Rect {
        if app.presentation.dock.is_some() {
            return self.dock_viewport(app);
        }
        if app.presentation.desktop.is_some() && !app.desktop_preview {
            return Rect {
                x: 0,
                y: 0,
                width: app.layout.rect.width,
                height: app.layout.rect.height,
            };
        }
        Rect {
            x: self.px(12),
            y: self.px(if self.has_title(app) { 48 } else { 12 }),
            width: (app.layout.rect.width - self.px(24)).max(0),
            height: if app.layout.collapsed && self.has_title(app) {
                0
            } else {
                (self.height(app)
                    - self.px(if self.has_title(app) { 48 } else { 12 })
                    - self.px(if self.has_status(app) { 36 } else { 12 }))
                .max(0)
            },
        }
    }
    /// Rounded visible span, shared by rendering and input-region construction.
    pub fn visible_span(&self, app: &BoxSession, y: i32) -> Option<(i32, i32)> {
        if app.presentation.dock.is_some() {
            let rect = self.dock_visible_rect(app);
            if y < rect.y || y >= rect.y + rect.height {
                return None;
            }
            let radius = self
                .px(i32::from(app.appearance.corner_radius))
                .max(0)
                .min((rect.width - 1).max(0) / 2)
                .min((rect.height - 1).max(0) / 2);
            let cy = y.clamp(rect.y + radius, rect.y + rect.height - radius - 1);
            let left =
                (0..=radius).find(|x| (x - radius).pow(2) + (y - cy).pow(2) <= radius.pow(2))?;
            return Some((rect.x + left, rect.x + rect.width - left));
        }
        if y < 0 || y >= self.height(app) {
            return None;
        }
        let width = app.layout.rect.width;
        let left = (0..=self
            .px(i32::from(app.appearance.corner_radius))
            .min((width - 1).max(0) / 2))
            .find(|x| self.inside(app, *x, y))?;
        Some((left, width - left))
    }
    /// Hit state only changes at an edge or item-column boundary on this row.
    pub fn interactive_spans(&self, app: &BoxSession, y: i32) -> Vec<(i32, i32)> {
        // A complete desktop input rectangle does not depend on item positions.
        // Avoid repeated hit testing (including target-position searches) per row.
        if app.desktop_surface
            && app.presentation.desktop.is_some()
            && app.presentation.dock.is_none()
            && !app.capture_desktop_drop
            && !app.layout.pass_blank
        {
            return self.visible_span(app, y).into_iter().collect();
        }
        self.fragmented_interactive_spans(app, y)
    }
    fn fragmented_interactive_spans(&self, app: &BoxSession, y: i32) -> Vec<(i32, i32)> {
        if app.presentation.dock.is_some() {
            return self.dock_spans(app, y, &self.dock_interactive_rects(app));
        }
        let Some((left, right)) = self.visible_span(app, y) else {
            return Vec::new();
        };
        let width = app.layout.rect.width;
        let mut boundaries = vec![
            left,
            right,
            self.px(6),
            self.px(12),
            width - self.px(12),
            width - self.px(6),
        ];
        if app.presentation.dock.is_some() {
            boundaries.push(self.px(30));
            let viewport = self.viewport(app);
            boundaries.extend([viewport.x, viewport.x + viewport.width]);
        }
        for rect in &app.desktop_drop_holes {
            if y >= rect.y && y < rect.y + rect.height {
                boundaries.extend([rect.x, rect.x + rect.width]);
            }
        }
        for slot in 0..if app.presentation.free_active() {
            app.entry_count()
        } else if app.presentation.desktop.is_some() {
            app.items.len()
        } else if app.presentation.dock.is_some() {
            self.rows(app)
        } else {
            self.columns(app)
        } {
            let rect = self.item_bounds(app, slot);
            boundaries.extend([rect.x, rect.x + rect.width]);
        }
        for boundary in &mut boundaries {
            *boundary = (*boundary).clamp(left, right);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut spans: Vec<(i32, i32)> = Vec::new();
        for pair in boundaries.windows(2) {
            if self.interactive(app, pair[0], y) {
                if let Some(last) = spans.last_mut().filter(|last| last.1 == pair[0]) {
                    last.1 = pair[1];
                } else {
                    spans.push((pair[0], pair[1]));
                }
            }
        }
        spans
    }
    pub fn inside(&self, app: &BoxSession, x: i32, y: i32) -> bool {
        if app.presentation.dock.is_some() {
            return self
                .visible_span(app, y)
                .is_some_and(|(a, b)| x >= a && x < b);
        }
        let w = app.layout.rect.width;
        let h = self.height(app);
        if x < 0 || y < 0 || x >= w || y >= h {
            return false;
        }
        if app.presentation.desktop.is_some() {
            return true;
        }
        let radius = self
            .px(i32::from(app.appearance.corner_radius))
            .max(0)
            .min((w - 1) / 2)
            .min((h - 1) / 2);
        let cx = x.clamp(radius, w - radius - 1);
        let cy = y.clamp(radius, h - radius - 1);
        (x - cx).pow(2) + (y - cy).pow(2) <= radius.pow(2)
    }
    pub fn hit(&self, app: &BoxSession, x: i32, y: i32) -> Hit {
        if !self.inside(app, x, y) {
            return Hit::Outside;
        }
        if app.capture_desktop_drop {
            if app
                .desktop_drop_holes
                .iter()
                .any(|rect| rect.contains(x, y))
            {
                return Hit::Outside;
            }
            return Hit::Blank;
        }
        if app.presentation.dock.is_some() {
            return self.dock_hit(app, x, y);
        }
        if app.presentation.desktop.is_some() {
            for slot in (0..app.items.len()).rev() {
                if self.item_rect(app, slot).contains(x, y) {
                    return Hit::Item(slot);
                }
            }
            if app.desktop_preview && self.has_title(app) && y < self.px(40) {
                return if x > app.layout.rect.width - self.px(38) {
                    Hit::Close
                } else if x > app.layout.rect.width - self.px(76) {
                    Hit::Collapse
                } else {
                    Hit::Title
                };
            }
            return Hit::Blank;
        }
        let w = app.layout.rect.width;
        let h = self.height(app);
        if x < self.px(6)
            || x >= w - self.px(6)
            || (!app.layout.collapsed && (y < self.px(6) || y >= h - self.px(6)))
        {
            return Hit::Resize;
        }
        if self.has_title(app) && y < self.px(40) {
            return if x > w - self.px(38) {
                Hit::Close
            } else if x > w - self.px(76) {
                Hit::Collapse
            } else {
                Hit::Title
            };
        }
        let viewport = self.viewport(app);
        if viewport.contains(x, y) {
            if app.presentation.free_active() {
                for slot in (0..app.entry_count()).rev() {
                    if self.item_rect(app, slot).contains(x, y) {
                        return self.entry_hit(app, slot);
                    }
                }
                return Hit::Blank;
            }
            let columns = self.columns(app);
            let width = (viewport.width / columns as i32).max(1);
            let column = ((x - viewport.x) / width) as usize;
            let row = ((y - viewport.y
                + (app.scroll_fraction * self.stride(app) as f64).round() as i32)
                / self.stride(app)) as usize;
            let slot = row * columns + column;
            let index = self.first_index(app) + slot;
            if column < columns
                && index < app.entry_count()
                && self.item_rect(app, slot).contains(x, y)
            {
                return self.entry_hit(app, index);
            }
        }
        if self.has_status(app) && y >= h - self.px(28) {
            Hit::Status
        } else {
            Hit::Blank
        }
    }
    pub fn interactive(&self, app: &BoxSession, x: i32, y: i32) -> bool {
        match self.hit(app, x, y) {
            Hit::Outside => false,
            Hit::Blank => {
                app.capture_desktop_drop
                    || ((app.presentation.desktop.is_none() || app.desktop_surface)
                        && !app.layout.pass_blank)
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod desktop_input_checks {
    use super::*;
    use crate::domain::{
        catalog::{Availability, Item, ItemKind, ItemTarget},
        desktop_surface::{DesktopPosition, DesktopSurface},
    };
    fn desktop() -> BoxSession {
        let mut app = BoxSession::preview(String::new());
        app.desktop_surface = true;
        app.layout.rect.width = 1920;
        app.layout.rect.height = 1080;
        app.layout.pass_blank = false;
        app.items = (0..120)
            .map(|i| Item {
                target: ItemTarget::Shell(format!("item-{i}")),
                name: format!("项目 {i}"),
                kind: ItemKind::Shell,
                availability: Availability::Available,
                metadata: Default::default(),
            })
            .collect();
        app.presentation.desktop = Some(DesktopSurface {
            positions: app
                .items
                .iter()
                .enumerate()
                .map(|(i, item)| DesktopPosition {
                    target: item.target.clone(),
                    x: (i as i32 % 16) * 100,
                    y: (i as i32 / 16) * 110,
                })
                .collect(),
        });
        app
    }
    #[test]
    fn complete_desktop_rectangle_matches_fragmented_hit_geometry() {
        let mut app = desktop();
        for scale in [1., 1.25, 1.5, 2.] {
            let view = BoxView { scale };
            for y in [-1, 0, 17, 108, 251, 1079, 1080] {
                assert_eq!(
                    view.interactive_spans(&app, y),
                    view.fragmented_interactive_spans(&app, y)
                );
            }
        }
        // Passthrough retains holes and preview retains its distinct policy.
        let view = BoxView { scale: 1. };
        app.layout.pass_blank = true;
        assert_eq!(view.interactive_spans(&app, 1000), Vec::<(i32, i32)>::new());
        app.desktop_surface = false;
        app.desktop_preview = true;
        app.layout.pass_blank = false;
        assert_eq!(
            view.interactive_spans(&app, 1000),
            view.fragmented_interactive_spans(&app, 1000)
        );
    }
    #[test]
    #[ignore = "manual release timing, pure geometry only"]
    fn measure_desktop_input_rows() {
        let app = desktop();
        let view = BoxView { scale: 1. };
        let rows = [0, 17, 108, 251, 700, 900, 1079];
        let start = std::time::Instant::now();
        for y in rows {
            std::hint::black_box(view.fragmented_interactive_spans(&app, y));
        }
        let old_ms = start.elapsed().as_secs_f64() * 1000.;
        let start = std::time::Instant::now();
        for y in rows {
            std::hint::black_box(view.interactive_spans(&app, y));
        }
        let new_ms = start.elapsed().as_secs_f64() * 1000.;
        println!(
            "desktop_input_rows items=120 sampled_rows=7 old_ms={old_ms:.6} new_ms={new_ms:.6}; geometry only, not desktop latency"
        );
    }
}
