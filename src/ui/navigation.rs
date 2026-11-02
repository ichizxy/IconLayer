//! Keyboard geometry shares the same layout and occlusion as mouse input.
use super::box_view::BoxView;
use crate::application::box_session::BoxSession;

#[derive(Clone, Copy)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}
impl BoxView {
    pub fn navigate(&self, app: &BoxSession, direction: Direction) -> Option<usize> {
        if app.items.is_empty() || app.layout.collapsed {
            return None;
        }
        let current = app
            .focused
            .as_ref()
            .and_then(|t| app.items.iter().position(|i| &i.target == t))
            .or_else(|| {
                app.selected
                    .last()
                    .copied()
                    .filter(|i| *i < app.items.len())
            });
        let eligible = |i: usize| {
            (!app.presentation.free_active() && !app.desktop_grid_active())
                || self.uncovered(app, i, self.item_bounds(app, i))
        };
        if matches!(direction, Direction::End) {
            return (0..app.items.len()).rev().find(|i| eligible(*i));
        }
        if matches!(direction, Direction::Home) || current.is_none() {
            return (0..app.items.len()).find(|i| eligible(*i));
        }
        let current = current.unwrap();
        let viewport = self.viewport(app);
        let extent = if app
            .presentation
            .dock
            .as_ref()
            .is_some_and(|d| !d.options.vertical())
        {
            viewport.width
        } else {
            viewport.height
        }
        .max(1);
        if !app.presentation.free_active() && !app.desktop_grid_active() {
            let columns = self.columns(app);
            let page = (extent / self.stride(app)).max(1) as usize * columns;
            let step = match direction {
                Direction::Left => -1,
                Direction::Right => 1,
                Direction::Up => -(columns as isize),
                Direction::Down => columns as isize,
                Direction::PageUp => -(page as isize),
                Direction::PageDown => page as isize,
                _ => 0,
            };
            return Some(current.saturating_add_signed(step).min(app.items.len() - 1));
        }
        let origin = self.item_bounds(app, current);
        let center = |r: crate::domain::layout::Rect| {
            (
                i64::from(r.x) * 2 + i64::from(r.width),
                i64::from(r.y) * 2 + i64::from(r.height),
            )
        };
        let (x, y) = center(origin);
        (0..app.items.len())
            .filter(|i| *i != current && eligible(*i))
            .filter_map(|i| {
                let bounds = self.item_bounds(app, i);
                let (nx, ny) = center(bounds);
                let (forward, side, lane) = match direction {
                    Direction::Left => (
                        x - nx,
                        (ny - y).abs(),
                        i64::from(origin.height + bounds.height),
                    ),
                    Direction::Right => (
                        nx - x,
                        (ny - y).abs(),
                        i64::from(origin.height + bounds.height),
                    ),
                    Direction::Up | Direction::PageUp => (
                        y - ny,
                        (nx - x).abs(),
                        i64::from(origin.width + bounds.width),
                    ),
                    Direction::Down | Direction::PageDown => (
                        ny - y,
                        (nx - x).abs(),
                        i64::from(origin.width + bounds.width),
                    ),
                    _ => return None,
                };
                let distance = if matches!(direction, Direction::PageUp | Direction::PageDown) {
                    forward - i64::from(extent) * 2
                } else {
                    forward
                };
                (forward > 0).then_some((
                    (side >= lane, distance * distance + side * side, side, i),
                    i,
                ))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, i)| i)
            .or(Some(current))
    }
    pub fn reveal_item(&self, app: &mut BoxSession, index: usize) {
        if index >= app.items.len() {
            return;
        }
        let viewport = self.viewport(app);
        let stride = f64::from(self.stride(app));
        let (start, end, extent) = if app.desktop_grid_active() {
            let y = app
                .presentation
                .desktop
                .as_ref()
                .and_then(|d| {
                    d.positions
                        .iter()
                        .find(|p| p.target == app.items[index].target)
                })
                .map_or(0., |p| f64::from(self.px(p.y)));
            (y, y + stride, f64::from(viewport.height))
        } else if app.presentation.free_active() {
            let y = f64::from(self.free_origin(app, index).1);
            (y, y + stride, f64::from(viewport.height))
        } else if let Some(dock) = &app.presentation.dock {
            (
                index as f64 * stride,
                (index + 1) as f64 * stride,
                f64::from(if dock.options.vertical() {
                    viewport.height
                } else {
                    viewport.width
                }),
            )
        } else {
            let row = index / self.columns(app);
            (
                row as f64 * stride,
                (row + 1) as f64 * stride,
                f64::from(viewport.height),
            )
        };
        let offset = app.scroll_position() * stride;
        let desired = if start < offset {
            start
        } else if end > offset + extent {
            (end - extent).min(start)
        } else {
            offset
        };
        app.set_scroll_position((desired / stride).clamp(0., self.maximum_scroll(app)));
    }
}
