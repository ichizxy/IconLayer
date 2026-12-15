//! Popup menu geometry in physical screen pixels. The host measures text
//! and owns row contents; only the row kinds affect vertical placement.
use crate::{Point, Rect};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub struct Scale {
    pub dpi: u32,
}

impl Scale {
    pub const ROW_DIP: i32 = 30;

    pub fn px(self, n: i32) -> i32 {
        (n * self.dpi as i32 + 48) / 96
    }

    pub fn pad(self) -> i32 {
        self.px(5)
    }

    fn row(self) -> i32 {
        self.px(Self::ROW_DIP)
    }

    pub fn title(self) -> i32 {
        self.px(40)
    }

    pub fn check_gap(self) -> i32 {
        self.px(23)
    }

    pub fn row_width(self, caption: i32, shortcut: i32, extra_check: bool) -> i32 {
        let gap = if shortcut == 0 { 0 } else { self.px(26) };
        let check = if extra_check { self.check_gap() } else { 0 };
        self.title() + caption + gap + shortcut + check + self.end()
    }

    pub fn end(self) -> i32 {
        self.px(28)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Item(usize),
    Scroll(i32),
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Navigation {
    Home,
    End,
    Up,
    Down,
    PageUp,
    PageDown,
}

#[derive(Clone, Copy, Debug)]
pub enum Anchor {
    Root(Point),
    Child { row: Rect, prefer_left: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    NoSpace,
    TooLong,
}

#[derive(Clone, Copy, Debug)]
pub enum RowKind {
    Item,
    Separator,
}

/// One open page. Rows keep their original indices even when clipped or disabled.
pub struct Layout {
    pub scale: Scale,
    pub area: Rect,
    pub selected: Option<usize>,
    pub leftward: bool,
    pub arrow: i32,
    edges: Vec<i32>,
    offset: i32,
    limit: i32,
}

impl Layout {
    pub fn new(
        rows: impl ExactSizeIterator<Item = RowKind>,
        scale: Scale,
        work: Rect,
        anchor: Anchor,
        desired: i32,
    ) -> Result<Self, LayoutError> {
        let pad = scale.pad();
        let margin = scale.px(3);
        let width = desired
            .clamp(scale.px(208), scale.px(460))
            .min(work.right - work.left - 2 * margin);
        let available = work.bottom - work.top - 2 * margin;
        if rows.len() == 0 || width < scale.px(100) || available < 3 * scale.row() {
            return Err(LayoutError::NoSpace);
        }
        let mut edges = Vec::with_capacity(rows.len() + 1);
        let mut content = 0i32;
        edges.push(content);
        for row in rows {
            let height = match row {
                RowKind::Separator => scale.px(9),
                RowKind::Item => scale.row(),
            };
            content = content.checked_add(height).ok_or(LayoutError::TooLong)?;
            edges.push(content);
        }
        let padded = content.checked_add(2 * pad).ok_or(LayoutError::TooLong)?;
        let height = padded.min(available);
        let arrow = if padded > height { scale.px(18) } else { 0 };
        let limit = (padded - height)
            .checked_add(2 * arrow)
            .ok_or(LayoutError::TooLong)?;
        let (x, y, leftward) = match anchor {
            Anchor::Root(point) => (point.x, point.y, false),
            Anchor::Child {
                row: p,
                prefer_left,
            } => {
                // Continue the cascade in its current direction when possible.
                let left = p.left - width + 1;
                let right = p.right - 1;
                let fits_left = left >= work.left + margin;
                let fits_right = right + width <= work.right - margin;
                let flip = match (fits_left, fits_right) {
                    (true, true) => prefer_left,
                    (false, false) => p.left - work.left > work.right - p.right,
                    _ => fits_left,
                };
                (if flip { left } else { right }, p.top - (pad + arrow), flip)
            }
        };
        let left = x.clamp(work.left + margin, work.right - width - margin);
        let top = y.clamp(work.top + margin, work.bottom - height - margin);
        Ok(Self {
            scale,
            area: Rect {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
            selected: None,
            leftward,
            arrow,
            edges,
            offset: 0,
            limit,
        })
    }

    pub fn child_anchor(&self, index: usize) -> Anchor {
        Anchor::Child {
            row: self.item(index),
            prefer_left: self.leftward,
        }
    }

    pub fn corridor(&self, child: &Self) -> Option<Corridor> {
        self.selected.map(|active| Corridor {
            active,
            row: self.item(active),
            area: child.area,
            leftward: child.leftward,
        })
    }

    pub fn viewport(&self) -> Rect {
        let inset = self.scale.pad() + self.arrow;
        Rect {
            top: self.area.top + inset,
            bottom: self.area.bottom - inset,
            ..self.area
        }
    }

    pub fn bounds(&self, index: usize) -> Option<Rect> {
        self.viewport().intersection(self.item(index))
    }

    pub fn visible(&self) -> std::ops::Range<usize> {
        let view = self.viewport();
        let end = self.offset + view.bottom - view.top;
        let first = self.edges.partition_point(|&edge| edge <= self.offset) - 1;
        first..self.edges.partition_point(|&edge| edge < end)
    }

    pub fn item(&self, index: usize) -> Rect {
        let view = self.viewport();
        Rect {
            top: view.top + self.edges[index] - self.offset,
            bottom: view.top + self.edges[index + 1] - self.offset,
            ..view
        }
    }

    pub fn hit(&self, point: Point) -> Hit {
        if !self.area.contains(point) {
            return Hit::None;
        }
        let view = self.viewport();
        if view.contains(point) {
            let y = point.y - view.top + self.offset;
            let index = self.edges.partition_point(|&edge| edge <= y) - 1;
            debug_assert!(self.bounds(index).is_some_and(|r| r.contains(point)));
            return Hit::Item(index);
        }
        if self.arrow > 0 {
            let direction = if point.y < view.top { -1 } else { 1 };
            if self.can_scroll(direction) {
                return Hit::Scroll(direction);
            }
        }
        Hit::None
    }

    pub fn can_scroll(&self, direction: i32) -> bool {
        if direction < 0 {
            self.offset > 0
        } else {
            self.offset < self.limit
        }
    }

    pub fn scroll(&mut self, ticks: i32) {
        self.offset = (self.offset + self.scale.row() * ticks).clamp(0, self.limit);
        self.selected = None;
    }

    pub fn select(&mut self, id: Option<usize>) {
        self.selected = id;
        if let Some(i) = id {
            let view = self.viewport();
            let row = self.item(i);
            self.offset += 0.clamp(row.bottom - view.bottom, row.top - view.top);
        }
    }

    /// Enabled state is queried live: expanding an empty lazy menu can
    /// disable its parent without changing that page's row geometry.
    pub fn navigate(&self, key: Navigation, enabled: impl Fn(usize) -> bool) -> Option<usize> {
        use Navigation::*;
        let mut cursor = if matches!(key, Home | End) {
            None
        } else {
            self.selected
        };
        let reverse = matches!(key, Up | End | PageUp);
        let steps = if matches!(key, PageUp | PageDown) {
            let view = self.viewport();
            ((view.bottom - view.top) / self.scale.row()).max(1)
        } else {
            1
        };
        let count = self.edges.len() - 1;
        for _ in 0..steps {
            let start = cursor.unwrap_or(if reverse { 0 } else { count - 1 });
            let next = (1..=count)
                .map(|step| {
                    (if reverse {
                        start + count - step
                    } else {
                        start + step
                    }) % count
                })
                .find(|&i| enabled(i));
            // Arrow keys wrap. A multi-row page stops at the last enabled item.
            if steps > 1
                && cursor
                    .zip(next)
                    .is_some_and(|(a, b)| if reverse { b >= a } else { b <= a })
            {
                break;
            }
            cursor = next;
        }
        cursor
    }
}

/// The active row and the child panel it opened, both in screen coordinates.
#[derive(Clone, Copy)]
pub struct Corridor {
    active: usize,
    row: Rect,
    area: Rect,
    leftward: bool,
}

/// The launch area is the full height of the active row, not the pixel
/// that first opened it. Keep the start of the current horizontal run:
/// moving within the row can change the intended departure point.
#[derive(Default)]
pub struct Travel {
    pub last: Option<Point>,
    source: Option<(usize, usize, i32)>,
}

impl Travel {
    pub fn start(&mut self, level: usize, index: usize, point: Point) {
        self.last = Some(point);
        self.source = Some((level, index, point.x));
    }

    pub fn delay(
        &mut self,
        level: usize,
        index: usize,
        point: Point,
        child: Option<Corridor>,
    ) -> bool {
        let previous = self.last.replace(point);
        if let (
            Some(Corridor {
                active,
                row,
                area,
                leftward: left,
            }),
            Some(last),
            Some((depth, id, origin)),
        ) = (child, previous, self.source)
            && depth == level
            && id == active
            && if left {
                point.x <= last.x
            } else {
                point.x >= last.x
            }
        {
            if index == active {
                return false;
            }
            if aiming(origin, row, point, area, left) {
                return true;
            }
        }
        self.source = Some((level, index, point.x));
        false
    }
}

/// Envelope of all segments from the active row to any point in the
/// submenu. The top/bottom widen towards the child but never narrow
/// before its near edge (the user may be aiming at the far edge).
/// Expand the sample by one physical pixel in *both* axes for integer
/// mouse coordinates, including the very first pixel of a steep line.
fn aiming(origin: i32, row: Rect, to: Point, child: Rect, leftward: bool) -> bool {
    let sign = if leftward { -1 } else { 1 };
    let edge = if leftward { child.right } else { child.left };
    let span = i64::from((edge - origin) * sign);
    let progress = i64::from((to.x - origin) * sign);
    if span <= 0 || !(0..=span).contains(&progress) {
        return false;
    }
    let reach = (progress + 1).min(span);
    let above = i64::from(row.top - child.top).max(0);
    let below = i64::from(child.bottom - row.bottom).max(0);
    i64::from(row.top - 1 - to.y) * span <= above * reach
        && i64::from(to.y - row.bottom) * span <= below * reach
}
