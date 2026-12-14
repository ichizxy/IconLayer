//! One set of physical rectangles for painting, hit testing and accessibility.
use super::{Row, Style};
use crate::{
    AppResult,
    model::{Point, Rect},
};
use std::rc::Rc;

impl Row {
    pub(in crate::menu) fn submenu(&self) -> bool {
        self.lazy.is_some() || !self.children.is_empty()
    }

    pub(in crate::menu) fn separator(&self) -> bool {
        self.label.is_empty() && self.command.is_none() && !self.submenu()
    }

    pub(in crate::menu) fn enabled(&self) -> bool {
        self.enabled
            && (self.command.is_some() ^ self.submenu())
            && (self.lazy.is_none() || self.folder || self.children.is_empty())
    }

    pub(in crate::menu) fn parts(&self) -> (&str, &str) {
        self.label
            .split_once('\t')
            .unwrap_or((&self.label, self.accelerator))
    }

    // A root shortcut can enter only the single, enabled management group.
    // Do not load Shell submenus or infer bindings from caption text.
    pub(in crate::menu) fn forwarded(rows: &[Self], shortcut: &str) -> Option<(usize, usize)> {
        if !matches!(shortcut, "Ctrl+Alt+M" | "F5" | "Ctrl+Z" | "Ctrl+Y") {
            return None;
        }
        let mut groups = rows.iter().enumerate().filter(|(_, row)| {
            row.forward_accelerators && row.enabled() && !row.children.is_empty()
        });
        let (parent, group) = groups.next()?;
        if groups.next().is_some() {
            return None;
        }
        Some((parent, accelerator(&group.children, shortcut)?))
    }

    // Windows uses && for a literal ampersand. Captions are never command IDs.
    pub(super) fn caption(&self) -> (String, Option<char>) {
        let mut chars = self.parts().0.chars();
        let mut name = String::new();
        let mut mnemonic = None;
        while let Some(ch) = chars.next() {
            if ch == '&' {
                if let Some(next) = chars.next() {
                    if next != '&' {
                        mnemonic.get_or_insert(next.to_ascii_uppercase());
                    }
                    name.push(next);
                }
            } else {
                name.push(ch);
            }
        }
        (name, mnemonic)
    }
}

pub(super) fn accelerator(rows: &[Row], binding: &str) -> Option<usize> {
    let mut matches = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| !binding.is_empty() && row.enabled() && row.accelerator == binding);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

// A moved command still owns its shortcut. Only descend into static user
// folders; never load a Shell branch or accept an ambiguous binding.
pub(super) fn folder_command(rows: &[Row], binding: &str) -> Option<usize> {
    fn visit(rows: &[Row], binding: &str, found: &mut Option<usize>) -> Option<()> {
        for row in rows.iter().filter(|row| row.enabled()) {
            if row.folder {
                visit(&row.children, binding, found)?;
            } else if row.accelerator == binding && found.replace(row.command?).is_some() {
                return None;
            }
        }
        Some(())
    }
    let mut found = None;
    visit(rows, binding, &mut found)?;
    found
}

/// The launch area is the full height of the active row, not the pixel
/// that first opened it. Keep the start of the current horizontal run:
/// moving within the row can change the intended departure point.
#[derive(Default)]
pub(super) struct Travel {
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
        child: Option<(usize, Rect, Rect, bool)>,
    ) -> bool {
        let previous = self.last.replace(point);
        if let (Some((active, row, area, left)), Some(last), Some((depth, id, origin))) =
            (child, previous, self.source)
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

#[derive(Clone, Copy)]
pub(super) struct Scale {
    pub dpi: u32,
    pub style: Style,
}

impl Scale {
    pub fn px(self, n: i32) -> i32 {
        (n * self.dpi as i32 + 48) / 96
    }

    pub fn pad(self) -> i32 {
        self.px(5)
    }

    pub fn row(self) -> i32 {
        self.px(30)
    }

    pub fn title(self) -> i32 {
        self.px(40)
    }

    pub fn end(self) -> i32 {
        self.px(28)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Item(usize),
    Scroll(i32),
    None,
}

pub(super) struct Panel {
    pub rows: Rc<[Row]>,
    pub scale: Scale,
    pub area: Rect,
    pub selected: Option<usize>,
    pub leftward: bool,
    pub arrow: i32,
    edges: Vec<i32>,
    offset: i32,
    limit: i32,
}

impl Panel {
    pub fn new(
        rows: impl Into<Rc<[Row]>>,
        scale: Scale,
        work: Rect,
        anchor: Point,
        parent: Option<(Rect, bool)>,
        desired: i32,
    ) -> AppResult<Self> {
        let rows = rows.into();
        let pad = scale.pad();
        let margin = scale.px(3);
        let width = desired
            .clamp(scale.px(208), scale.px(460))
            .min(work.right - work.left - 2 * margin);
        let available = work.bottom - work.top - 2 * margin;
        if rows.is_empty() || width < scale.px(100) || available < 3 * scale.row() {
            return Err("工作区不足或没有菜单项".into());
        }
        let mut edges = vec![0i32];
        for row in rows.iter() {
            let height = if row.separator() {
                scale.px(9)
            } else {
                scale.row()
            };
            edges.push(
                edges
                    .last()
                    .unwrap()
                    .checked_add(height)
                    .ok_or("菜单过长")?,
            );
        }
        let content = *edges.last().unwrap();
        let height = (content + 2 * pad).min(available);
        let arrow = if content > height - 2 * pad {
            scale.px(18)
        } else {
            0
        };
        let limit = content + 2 * (pad + arrow) - height;
        let (x, leftward) = if let Some((p, prefer_left)) = parent {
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
            (if flip { left } else { right }, flip)
        } else {
            (anchor.x, false)
        };
        let left = x.clamp(work.left + margin, work.right - width - margin);
        let top = (anchor.y - if parent.is_some() { pad + arrow } else { 0 })
            .clamp(work.top + margin, work.bottom - height - margin);
        Ok(Self {
            rows,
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

    pub fn viewport(&self) -> Rect {
        let inset = self.scale.pad() + self.arrow;
        Rect {
            top: self.area.top + inset,
            bottom: self.area.bottom - inset,
            ..self.area
        }
    }

    pub fn bounds(&self, index: usize) -> Option<Rect> {
        let view = self.viewport();
        let item = self.item(index);
        let top = item.top.max(view.top);
        let bottom = item.bottom.min(view.bottom);
        (top < bottom).then_some(Rect {
            top,
            bottom,
            ..view
        })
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
            return Hit::Item(self.edges.partition_point(|&edge| edge <= y) - 1);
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
            self.offset = self
                .offset
                .clamp(self.edges[i + 1] - (view.bottom - view.top), self.edges[i]);
        }
    }

    pub fn next(&self, from: Option<usize>, reverse: bool) -> Option<usize> {
        let count = self.rows.len();
        let start = from.unwrap_or(if reverse { 0 } else { count - 1 });
        (1..=count)
            .map(|step| {
                (if reverse {
                    start + count - step
                } else {
                    start + step
                }) % count
            })
            .find(|&i| self.rows[i].enabled())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lazy_parent_has_one_source_and_cannot_be_a_command() {
        let mut row = Row {
            label: "发送到(&N)".into(),
            lazy: Some(0),
            enabled: true,
            ..Row::default()
        };
        assert!(row.submenu() && row.enabled() && !row.separator());
        row.command = Some(1);
        assert!(!row.enabled());
        row.command = None;
        row.children.push(Row::default());
        assert!(!row.enabled());
    }

    #[test]
    fn shortcut_and_literal_ampersand_are_not_mnemonics() {
        let mut row = Row {
            label: "A && B(&z)\tCtrl+Z".into(),
            ..Row::default()
        };
        assert_eq!(row.caption(), ("A & B(z)".into(), Some('Z')));
        row.label = "A && B\tCtrl+Z".into();
        assert_eq!(row.caption(), ("A & B".into(), None));
    }

    #[test]
    fn shortcuts_cross_only_enabled_user_folders_and_must_be_unique() {
        let copy = Row {
            label: "复制".into(),
            enabled: true,
            command: Some(5),
            accelerator: "Ctrl+C",
            ..Row::default()
        };
        let folder = |child| Row {
            label: "常用".into(),
            enabled: true,
            folder: true,
            children: vec![child],
            ..Row::default()
        };
        let mut nested = folder(folder(copy.clone()));
        let binding = |row: &Row| folder_command(std::slice::from_ref(row), "Ctrl+C");
        assert_eq!(binding(&nested), Some(5));
        assert_eq!(folder_command(&[nested.clone(), copy], "Ctrl+C"), None);
        nested.children[0].enabled = false;
        assert_eq!(binding(&nested), None);
        nested.children[0].enabled = true;
        nested.children[0].folder = false;
        assert_eq!(binding(&nested), None);
    }

    #[test]
    fn a_shell_caption_is_not_an_accelerator_binding() {
        let fake = Row {
            label: "删除(&D)\tCtrl+C".into(),
            enabled: true,
            command: Some(27),
            ..Row::default()
        };
        let copy = Row {
            label: "复制".into(),
            enabled: true,
            command: Some(42),
            accelerator: "Ctrl+C",
            ..Row::default()
        };
        assert_eq!(copy.parts(), ("复制", "Ctrl+C"));
        assert_eq!(accelerator(std::slice::from_ref(&fake), "Ctrl+C"), None);
        assert_eq!(accelerator(&[fake, copy.clone()], "Ctrl+C"), Some(1));
        assert_eq!(accelerator(&[copy.clone(), copy.clone()], "Ctrl+C"), None);
        assert_eq!(
            accelerator(
                &[Row {
                    enabled: false,
                    ..copy
                }],
                "Ctrl+C"
            ),
            None
        );
    }

    #[test]
    fn rounded_diagonal_uses_the_departure_point_on_both_sides() {
        for sign in [-1, 1] {
            let child = Rect {
                left: 531 * sign - 144,
                right: 531 * sign + 144,
                top: 240,
                bottom: 340,
            };
            let row = Rect {
                top: 248,
                bottom: 290,
                ..Rect::default()
            };
            let target = Some((4, row, child, sign < 0));
            let mut travel = Travel::default();
            let point = |x| Point {
                x: sign * x,
                y: 269 + ((x - 244) * 68 + 71) / 143,
            };
            assert_eq!((point(287).y, point(288).y), (289, 290));
            for x in 244..387 {
                let p = point(x);
                let sibling = p.y >= 290;
                let index = if sibling { 5 } else { 4 };
                assert_eq!(travel.delay(0, index, p, target), sibling, "{p:?}");
            }
            assert!(!travel.delay(0, 5, point(351), target));
        }
    }

    #[test]
    fn full_row_to_third_panel_survives_quantization_and_repositioning() {
        // Actual 144-DPI rectangles: New > Plain text > LOG. Mirror the
        // cascade in both axes and test integer sampling by x and by y.
        for dpi in [96, 120, 144, 168, 192] {
            let px = |value: i32| (value * dpi + 72) / 144;
            for horizontal in [-1, 1] {
                for vertical in [-1, 1] {
                    let x = |v| horizontal * px(v);
                    let y = |v| vertical * px(v);
                    let row = Rect {
                        left: x(1831).min(x(2123)),
                        right: x(1831).max(x(2123)),
                        top: y(385).min(y(427)),
                        bottom: y(385).max(y(427)),
                    };
                    let child = Rect {
                        left: x(2122).min(x(2410)),
                        right: x(2122).max(x(2410)),
                        top: y(377).min(y(687)),
                        bottom: y(377).max(y(687)),
                    };
                    let target = Some((1, row, child, horizontal < 0));
                    for (start_x, start_y, end_x) in [
                        (1977, 425, 2122),
                        (1977, 420, 2180),
                        (2119, 426, 2122),
                        (1950, 386, 2403),
                    ] {
                        let origin = Point {
                            x: x(start_x),
                            y: y(start_y),
                        };
                        let dx = (x(end_x) - origin.x).abs();
                        let dy = (y(658) - origin.y).abs();
                        for steps in [dx, dx.max(dy)] {
                            let mut travel = Travel::default();
                            travel.start(
                                1,
                                1,
                                Point {
                                    x: origin.x,
                                    y: y(406),
                                },
                            );
                            assert!(!travel.delay(1, 1, origin, target));
                            for step in 1..steps {
                                let offset = |distance| (distance * step + steps / 2) / steps;
                                let point = Point {
                                    x: origin.x + horizontal * offset(dx),
                                    y: origin.y + vertical * offset(dy),
                                };
                                if (point.x - x(2122)) * horizontal >= 0 {
                                    break;
                                }
                                let sibling = !(row.top..row.bottom).contains(&point.y);
                                let index = if sibling { 2 } else { 1 };
                                assert_eq!(
                                    travel.delay(1, index, point, target),
                                    sibling,
                                    "dpi={dpi}, {origin:?} -> {point:?}, child={child:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mirrored_child_corridor_preserves_diagonal_but_not_reverse_motion() {
        for sign in [-1, 1] {
            let child = Rect {
                left: 100 * sign - 30,
                right: 100 * sign + 30,
                top: -25,
                bottom: 90,
            };
            let start = Point {
                x: 10 * sign,
                y: 10,
            };
            let toward = Point {
                x: 50 * sign,
                y: 55,
            };
            let row = Rect {
                top: 0,
                bottom: 20,
                ..Rect::default()
            };
            assert!(aiming(start.x, row, toward, child, sign < 0));
            assert!(!aiming(toward.x, row, start, child, sign < 0));
            assert!(!aiming(
                start.x,
                row,
                Point {
                    x: 15 * sign,
                    y: 75
                },
                child,
                sign < 0
            ));
        }
    }

    #[test]
    fn scroll_hit_and_focus_share_geometry_with_separators() {
        let rows: Vec<_> = (0..40)
            .map(|i| {
                if i % 3 == 2 {
                    Row::default()
                } else {
                    Row {
                        label: i.to_string(),
                        enabled: i % 3 == 0,
                        command: Some(i),
                        ..Row::default()
                    }
                }
            })
            .collect();
        let scale = Scale {
            dpi: 168,
            style: Style::Custom,
        };
        let work = Rect {
            left: -740,
            top: -720,
            right: 0,
            bottom: -400,
        };
        let mut p = Panel::new(
            rows.as_slice(),
            scale,
            work,
            Point { x: -2, y: -450 },
            None,
            345,
        )
        .unwrap();
        p.select(p.next(None, true));
        assert_eq!(p.selected, Some(39));
        assert_eq!(p.bounds(39), Some(p.item(39)));
        assert!(p.bounds(0).is_none());
        assert_eq!(p.next(p.selected, false), Some(0));
        p.scroll(-2);
        for i in 0..rows.len() {
            assert_eq!(p.visible().contains(&i), p.bounds(i).is_some());
            if let Some(rect) = p.bounds(i) {
                for y in [rect.top, rect.bottom - 1] {
                    assert_eq!(
                        p.hit(Point {
                            x: rect.left + 5,
                            y
                        }),
                        Hit::Item(i)
                    );
                }
            }
        }
    }
}
