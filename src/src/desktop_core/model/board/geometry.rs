//! DIP placement is durable. Viewport limits, monitor fallback and hover are not.
use super::*;
use ui_core::corner_inset;

pub(super) fn px(dpi: u32, dip: i32) -> i32 {
    (f64::from(dip) * f64::from(dpi.max(1)) / 96.).round() as i32
}

pub(super) fn dip(dpi: u32, px: i32) -> i32 {
    (f64::from(px) * 96. / f64::from(dpi.max(1))).round() as i32
}

pub(super) fn w(r: Rect) -> i32 {
    r.right - r.left
}
pub(super) fn h(r: Rect) -> i32 {
    r.bottom - r.top
}

pub(super) fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        left: x,
        top: y,
        right: x + width.max(0),
        bottom: y + height.max(0),
    }
}

pub(super) fn center(r: Rect) -> Point {
    r.middle()
}

pub(super) fn shift(r: Rect, x: i32, y: i32) -> Rect {
    rect(r.left + x, r.top + y, w(r), h(r))
}

fn inset(r: Rect, dx: i32, dy: i32) -> Rect {
    let x = dx.min((w(r) - 1).max(0) / 2);
    let y = dy.min((h(r) - 1).max(0) / 2);
    rect(r.left + x, r.top + y, w(r) - 2 * x, h(r) - 2 * y)
}

pub(super) fn nearest(monitors: &[Monitor], p: Point) -> Option<&Monitor> {
    monitors.iter().min_by_key(|m| {
        let r = m.work;
        let dx = i64::from(p.x.abs_diff(p.x.clamp(r.left, r.right - 1)));
        let dy = i64::from(p.y.abs_diff(p.y.clamp(r.top, r.bottom - 1)));
        dx * dx + dy * dy
    })
}

const HIDDEN_RAIL: i32 = 13;

// At larger em sizes a fixed six DIP allowance cuts into the descenders.
pub(super) fn label_height(s: Style) -> i32 {
    s.font_size + (s.font_size / 4).max(6)
}

fn resize_band(dpi: u32) -> i32 {
    px(dpi, 5).max(2)
}

fn rail(panel: &Panel, folded: bool) -> i32 {
    if folded {
        panel.style.header_height.max(34)
    } else if panel.style.header != Header::None {
        panel.style.header_height
    } else if panel.tabs.len() > 1 {
        30
    } else {
        HIDDEN_RAIL
    }
}

// Grid and list own fixed cells. Use their existing breathing room first,
// then reserve the full lens before measuring the viewport or a resize.
struct BoxCell {
    nominal: i32,
    zoomed: i32,
    line: i32,
    caption: i32,
    image_column: i32,
    width: i32,
    height: i32,
    padding: (i32, i32),
}

impl BoxCell {
    fn columns(&self, width: i32, gap: i32) -> usize {
        ((width + gap) / (self.width + gap).max(1)).max(1) as usize
    }

    fn new(s: Style, dpi: u32) -> Self {
        let dp = |v| px(dpi, v);
        let nominal = dp(if s.layout == Layout::Details {
            (s.icon_size / 2).max(16)
        } else {
            s.icon_size
        });
        let zoomed = (nominal * (100 + s.zoom) + 50) / 100;
        let line = if s.labels || s.layout == Layout::Details {
            dp(label_height(s))
        } else {
            0
        };
        let caption = if s.layout == Layout::Grid && s.labels {
            line + dp(2)
        } else {
            0
        };
        let image_column = (nominal + dp(8)).max(zoomed);
        let (width, height) = if s.layout == Layout::Details {
            (
                image_column + dp(12 + 2 * s.font_size),
                (nominal.max(line) + dp(10)).max(zoomed),
            )
        } else if s.layout.list() {
            // Keep the whole text column still, even on a one-row list.
            let text = if s.labels {
                dp(12 + 2 * s.font_size)
            } else {
                0
            };
            (image_column + text, (nominal.max(line) + dp(6)).max(zoomed))
        } else {
            let text = if s.labels {
                dp(72.max(3 * s.font_size)) + dp(8)
            } else {
                0
            };
            (image_column.max(text), image_column + caption)
        };
        // Keep even the top and bottom outer corners of a full-size square
        // off the diagonal resize grip, including with no header.
        let radius = dp(s.radius);
        let bottom = dp(7).max((radius + 2) / 3);
        let edge = corner_inset(radius, bottom.min(dp(HIDDEN_RAIL))) + resize_band(dpi);
        let side = dp(8).max(edge - (image_column - zoomed) / 2);
        Self {
            nominal,
            zoomed,
            line,
            caption,
            image_column,
            width,
            height,
            padding: (side, bottom),
        }
    }
}

pub(super) fn minimum(panel: &Panel, dpi: u32, edge: Edge) -> (i32, i32) {
    let s = Style {
        edge,
        ..panel.style
    };
    let cell = s.icon_size + 16 + if s.labels { label_height(s) + 4 } else { 0 };
    let strip = rail(panel, false);
    let (x, y) = match s.layout {
        Layout::Dock if s.edge.vertical() => ((s.icon_size + 20).max(68), strip + cell.max(94)),
        Layout::Dock => (142, strip + cell - 4),
        Layout::Grid => (150, strip + cell.max(72)),
        Layout::Details => (244, strip),
        Layout::List | Layout::Columns => (166, strip + s.icon_size.max(s.font_size) + 16),
    };
    let (width, height) = (px(dpi, x), px(dpi, y));
    if s.layout == Layout::Dock {
        let (cell_w, cell_h, _) = dock_cell(s, dpi);
        return (
            width.max(cell_w + 2 * px(dpi, 8)),
            height.max(px(dpi, strip) + cell_h + px(dpi, 7)),
        );
    }
    let cell = BoxCell::new(s, dpi);
    let (side, bottom) = cell.padding;
    (
        width.max(2 * side + cell.width),
        height.max(
            px(dpi, strip)
                + details::heading(s, dpi)
                + cell.height
                + bottom
                + if s.layout == Layout::Details {
                    px(dpi, 12)
                } else {
                    0
                },
        ),
    )
}

// A free Dock and its pinned vertical counterpart can have very different
// extents even after swapping their size limits. Measure before anchoring.
pub(super) fn projected_size(
    panel: &Panel,
    edge: Edge,
    p: &Placement,
    m: &Monitor,
    folded: bool,
    total: usize,
) -> (i32, i32) {
    let dpi = m.dpi;
    let work = m.work;
    let (min_w, min_h) = minimum(panel, dpi, edge);
    let mut width = px(dpi, p.width).max(min_w);
    let mut height = px(dpi, p.height).max(min_h);
    if panel.style.fit_content && !folded && panel.active_tab().browse.root.is_none() {
        let s = Style {
            edge,
            ..panel.style
        };
        let dp = |n| px(dpi, n);
        let gap = dp(if s.layout == Layout::Details {
            s.gap / 4
        } else {
            s.gap
        });
        let length = |size: i32, n: usize| (size + gap).saturating_mul(n.max(1) as i32) - gap;
        let rail = dp(rail(panel, false));
        if s.layout == Layout::Dock {
            let (cw, ch, _) = dock_cell(s, dpi);
            let vertical = s.edge.vertical();
            let x = length(cw, if vertical { 1 } else { total });
            let y = length(ch, if vertical { total } else { 1 });
            width = width.min(x.saturating_add(2 * dp(8)).max(min_w));
            height = height.min(y.saturating_add(rail + dp(7)).max(min_h));
        } else {
            let cell = BoxCell::new(s, dpi);
            let (side, bottom) = cell.padding;
            let columns = if s.layout == Layout::Grid {
                let count = cell
                    .columns(width.min(w(work)) - 2 * side, gap)
                    .min(total.max(1));
                width = width.min((length(cell.width, count) + 2 * side).max(min_w));
                count
            } else {
                1
            };
            height = height.min(
                length(cell.height, total.div_ceil(columns))
                    .saturating_add(
                        rail + details::heading(s, dpi)
                            + bottom
                            + if s.layout == Layout::Details {
                                dp(12)
                            } else {
                                0
                            },
                    )
                    .max(min_h),
            );
        }
    }
    if folded {
        width = width.clamp(px(dpi, 142), px(dpi, 224));
        height = px(dpi, rail(panel, true));
    }
    (width.min(w(work)), height.min(h(work)))
}

pub(super) fn bounds(
    panel: &Panel,
    p: &Placement,
    m: &Monitor,
    folded: bool,
    total: usize,
) -> Rect {
    let dpi = m.dpi;
    let work = m.work;
    let (width, height) = projected_size(panel, panel.style.edge, p, m, folded, total);
    let mut left = work.left + px(dpi, p.x);
    let mut top = work.top + px(dpi, p.y);
    if panel.style.layout == Layout::Dock {
        let pad = px(dpi, 8);
        match panel.style.edge {
            Edge::Top => top = work.top + pad,
            Edge::Bottom => top = work.bottom - height - pad,
            Edge::Left => left = work.left + pad,
            Edge::Right => left = work.right - width - pad,
            Edge::Free => {}
        }
    }
    rect(
        left.clamp(work.left, work.right - width),
        top.clamp(work.top, work.bottom - height),
        width,
        height,
    )
}

impl PanelFrame {
    pub fn contour(&self) -> ui_core::Contour {
        ui_core::Contour {
            bounds: self.bounds,
            radius: self.radius,
        }
    }

    pub fn viewport(&self) -> Option<Rect> {
        self.bounds.intersection(self.content)
    }

    fn resize_inset(&self) -> i32 {
        if self.locked || self.collapsed {
            0
        } else {
            resize_band(self.dpi)
        }
    }

    fn controls(&self) -> impl Iterator<Item = (Part, Rect)> + '_ {
        self.fold
            .map(|r| (Part::Fold, r))
            .into_iter()
            .chain(self.more.map(|r| (Part::More, r)))
            .chain(self.tabs.iter().map(|t| (Part::Tab(t.id), t.bounds)))
    }

    pub fn control_target(&self, part: Part, above: &[Self]) -> Option<Target> {
        let (_, rect) = self.controls().find(|(key, _)| *key == part)?;
        let blocked: Vec<_> = self
            .controls()
            .take_while(|(key, _)| *key != part)
            .filter_map(|(_, r)| r.intersection(rect))
            .chain(
                self.slots
                    .iter()
                    .filter(|s| self.lifted(s))
                    .filter_map(|s| s.icon.intersection(rect)),
            )
            .collect();
        self.region(rect.intersection(self.grip)?, above, &blocked)
    }

    pub(super) fn item_target(&self, slot: &Slot, above: &[Self], moving: bool) -> Option<Target> {
        let view = self.viewport()?;
        let raised = self.lifted(slot);
        let mut blocked = Vec::new();
        let mut padding = Vec::new();
        if !raised && self.grip.overlaps(view) {
            blocked.push(self.grip);
        }
        // Resting cells are disjoint. During a scroll only competing artwork
        // can beat artwork; padding never does. Match part's tie-break order.
        if moving || self.paint.scrolling || self.style.layout == Layout::Dock {
            let area = slot.bounds.enclosing(slot.icon);
            for other in &self.slots {
                if !other.interactive()
                    || other.id == slot.id
                    || !area.overlaps(other.bounds.enclosing(other.icon))
                {
                    continue;
                }
                if (self.lifted(other), other.priority()) > (raised, slot.priority()) {
                    blocked.extend(other.artwork().filter(|r| area.overlaps(*r)));
                    padding.push(other.bounds);
                } else {
                    padding.extend(other.artwork().filter(|r| area.overlaps(*r)));
                }
            }
        }
        let mut regions = slot.artwork().filter_map(|r| {
            if raised && r == slot.icon {
                self.coverage(r, above, &blocked, true)
            } else {
                self.region(r.intersection(view)?, above, &blocked)
            }
        });
        // Padding alone is never a command target. Prefer the icon, then the
        // visible caption, even when the cell itself is only partly exposed.
        let mut target = regions.next()?;
        if !padding.is_empty() {
            for region in regions {
                target.bounds = target.bounds.enclosing(region.bounds);
            }
            blocked.append(&mut padding);
        }
        if let Some(cell) = slot
            .bounds
            .intersection(view)
            .and_then(|r| self.region(r, above, &blocked))
        {
            target.bounds = cell.bounds.enclosing(target.bounds);
        }
        Some(target)
    }

    /// Keep a real command anchor as well as UIA's rectangular envelope.
    /// Only a corner, resize band or overlap requires looking at individual rows.
    fn region(&self, r: Rect, above: &[Self], blocked: &[Rect]) -> Option<Target> {
        self.coverage(r, above, blocked, false)
    }

    fn coverage(&self, r: Rect, above: &[Self], blocked: &[Rect], raised: bool) -> Option<Target> {
        let face = if raised {
            ui_core::Contour {
                bounds: r,
                radius: 0,
            }
        } else {
            self.contour()
        };
        let d = if raised { 0 } else { self.resize_inset() };
        let mut r = face.bounds.intersection(r)?;
        r.top = r.top.max(face.bounds.top + d);
        r.bottom = r.bottom.min(face.bounds.bottom - d);
        if r.top >= r.bottom {
            return None;
        }
        let fits = |y| {
            face.span(y)
                .is_some_and(|(l, h)| l + d <= r.left && r.right <= h - d)
        };
        let centre = r.middle();
        if fits(r.top)
            && fits(r.bottom - 1)
            && blocked.is_empty()
            && above.iter().all(|p| !p.visual_bounds().overlaps(r))
        {
            return Some(Target {
                bounds: r,
                anchor: centre,
            });
        }
        let r = face.clip(r)?;
        let mut target: Option<Target> = None;
        for y in r.top..r.bottom {
            let Some((l, h)) = face.span(y) else { continue };
            let mut x = r.left.max(l + d);
            let end = r.right.min(h - d);
            let masks = above.iter().flat_map(|p| p.masks(y)).chain(
                blocked
                    .iter()
                    .filter_map(|b| (b.top..b.bottom).contains(&y).then_some((b.left, b.right))),
            );
            while let Some((left, right)) = next_run(&mut x, end, masks.clone()) {
                let row = rect(left, y, right - left, 1);
                let t = target.get_or_insert(Target {
                    bounds: row,
                    anchor: row.middle(),
                });
                t.bounds = t.bounds.enclosing(row);
                if row.contains(centre) {
                    t.anchor = centre;
                }
            }
        }
        target
    }

    fn masks(&self, y: i32) -> impl Iterator<Item = (i32, i32)> + Clone + '_ {
        self.contour().span(y).into_iter().chain(
            self.slots
                .iter()
                .filter(move |s| self.lifted(s) && (s.icon.top..s.icon.bottom).contains(&y))
                .map(|s| (s.icon.left, s.icon.right)),
        )
    }

    pub fn hit(&self, p: Point) -> Option<Hit> {
        if self.style.layout == Layout::Dock
            && let Some(s) = self
                .slots
                .iter()
                .filter(|s| self.lifted(s) && s.icon.contains(p))
                .max_by_key(|s| s.priority())
        {
            return Some(Hit {
                panel: self.id,
                part: Part::Item(s.id),
            });
        }
        let span = self.contour().span(p.y)?;
        if !(span.0..span.1).contains(&p.x) {
            return None;
        }
        Some(Hit {
            panel: self.id,
            part: self.part(p, span),
        })
    }

    fn part(&self, p: Point, (l, rr): (i32, i32)) -> Part {
        let r = self.bounds;
        let d = self.resize_inset();
        if d > 0 {
            let side = |l: i32, r: i32| {
                if l < d {
                    -1
                } else if r < d {
                    1
                } else {
                    0
                }
            };
            let mut x = side(p.x - r.left, r.right - 1 - p.x);
            let mut y = side(p.y - r.top, r.bottom - 1 - p.y);
            // Rounded corners still need a diagonal resize target.
            if self.radius > 0
                && (p.x - l).min(rr - 1 - p.x) < d
                && (p.y - r.top).min(r.bottom - 1 - p.y) < self.radius.max(2 * d)
            {
                x = if p.x < center(r).x { -1 } else { 1 };
                y = if p.y < center(r).y { -1 } else { 1 };
            }
            if x != 0 || y != 0 {
                return Part::Resize { x, y };
            }
        }
        if self.grip.contains(p) {
            return self
                .controls()
                .find(|(_, r)| r.contains(p))
                .map_or(Part::Grip, |(part, _)| part);
        }
        if self.collapsed && !self.paint.peek.is_empty() {
            return Part::Grip;
        }
        if let Some(table) = self.details()
            && (self.content.left..self.content.right).contains(&p.x)
            && let Some(part) = table.hit(p)
        {
            return part;
        }
        if !self.collapsed
            && self.viewport().is_some_and(|r| r.contains(p))
            && let Some(slot) = self
                .slots
                .iter()
                .filter(|s| s.interactive() && (s.bounds.contains(p) || s.icon.contains(p)))
                // Scrolling can superimpose two slots. Prefer the actual
                // image/text over cell padding, then opacity, then paint order.
                .max_by_key(|s| (s.artwork().any(|r| r.contains(p)), s.priority()))
        {
            return Part::Item(slot.id);
        }
        Part::Body
    }

    pub(super) fn horizontal(&self) -> bool {
        self.style.layout == Layout::Columns
            || self.style.layout == Layout::Dock && !self.style.edge.vertical()
    }

    fn header(&mut self, panel: &Panel) {
        let s = self.style;
        let r = self.grip;
        let dp = |n| px(self.dpi, n);
        let controls = s.header != Header::None || self.collapsed;
        let size = (h(r) - dp(4)).clamp(1, dp(28).max(1));
        let arc = corner_inset(self.radius, (h(r) - 1).max(0) / 2) + self.resize_inset();
        let margin = (self.radius / 2)
            .max(dp(9))
            .min(w(r) / 5)
            .max(arc - size / 2 + 1);
        let mut right = r.right - margin;
        if controls && w(r) > dp(58) {
            let y = r.top + (h(r) - size) / 2;
            right -= size;
            self.fold = Some(rect(right, y, size, size));
            if w(r) >= dp(138) {
                right -= size;
                self.more = Some(rect(right, y, size, size));
            }
        }
        if panel.tabs.len() == 1 || self.collapsed {
            if controls {
                self.title = Some(rect(
                    r.left + margin,
                    r.top,
                    right - r.left - margin - dp(2),
                    h(r),
                ));
            }
            return;
        }

        // Only render complete labels. Scrolling this strip cycles through
        // *all* tabs, including those outside the active window.
        let start = r.left + margin.max(dp(21)).min(w(r) / 3);
        let available = (right - start).max(1);
        let count = panel
            .tabs
            .len()
            .min((available / dp(62).max(1)).max(1) as usize);
        let active = panel
            .tabs
            .iter()
            .position(|t| t.id == panel.active)
            .unwrap_or(0);
        let first = active
            .saturating_sub(count / 2)
            .min(panel.tabs.len() - count);
        let step = (available / count as i32).min(dp(146)).max(1);
        for i in 0..count {
            let index = first + i;
            let t = &panel.tabs[index];
            let bar = rect(start + i as i32 * step, r.top, step, h(r));
            let bounds = inset(bar, dp(1), dp(3));
            if t.id == panel.active {
                self.indicator = Some(bounds);
            }
            self.tabs.push(TabFrame {
                id: t.id,
                index,
                bounds,
                name: t.name.clone(),
            });
        }
    }

    pub(super) fn thumb(&mut self, size: i32, offset: i32) {
        let r = self.content;
        let horizontal = self.horizontal();
        let edge = px(self.dpi, 2).max(1);
        self.scroll = Some(if horizontal {
            rect(r.left + offset, self.bounds.bottom - 2 * edge, size, edge)
        } else {
            rect(self.bounds.right - 2 * edge, r.top + offset, edge, size)
        });
    }
}

pub(super) fn exposed(icon: Rect, over: &[PanelFrame]) -> bool {
    let centre = icon.middle();
    if !icon.contains(centre) {
        return false;
    }
    over.iter().all(|p| p.hit(centre).is_none())
        || (icon.top..icon.bottom).any(|y| {
            let masks = over.iter().flat_map(|p| p.masks(y));
            let mut x = icon.left;
            next_run(&mut x, icon.right, masks).is_some()
        })
}

// Skip entire covered intervals, including overlapping masks in any z-order.
fn next_run(
    x: &mut i32,
    end: i32,
    masks: impl Iterator<Item = (i32, i32)> + Clone,
) -> Option<(i32, i32)> {
    while *x < end {
        let start = *x;
        let mut stop = end;
        for (left, right) in masks.clone() {
            if left <= *x {
                *x = (*x).max(right);
            } else {
                stop = stop.min(left);
            }
        }
        if *x == start {
            *x = stop;
            return Some((start, stop));
        }
    }
    None
}

pub(super) fn project(
    panel: &Panel,
    m: &Monitor,
    items: &[usize],
    first: Offset,
    pointer: Option<Point>,
    collapsed: bool,
    bounds_override: Option<Rect>,
    widths: [u16; 5],
) -> PanelFrame {
    let s = panel.style;
    let dpi = m.dpi;
    let dp = |v| px(dpi, v);
    let r = bounds_override
        .unwrap_or_else(|| bounds(panel, &panel.placement, m, collapsed, items.len()));
    let grip = rect(r.left, r.top, w(r), dp(rail(panel, collapsed)).min(h(r)));
    let cell = (s.layout != Layout::Dock).then(|| BoxCell::new(s, dpi));
    let (side, bottom) = cell.as_ref().map_or((dp(8), dp(7)), |c| c.padding);
    let pad = side.min((w(r) - 1) / 2).max(0);
    let content = rect(
        r.left + pad,
        grip.bottom,
        w(r) - 2 * pad,
        r.bottom - grip.bottom - bottom,
    );
    let mut frame = PanelFrame {
        id: panel.id,
        design: Design::default(),
        active: panel.active,
        sort: panel.active_tab().sort,
        widths,
        resizing_column: None,
        pan: 0,
        nav_height: 0,
        name: panel.active_tab().name.clone(),
        dpi,
        style: s,
        locked: panel.locked,
        collapsed,
        bounds: r,
        radius: 0,
        grip,
        title: None,
        fold: None,
        more: None,
        tabs: Vec::new(),
        indicator: None,
        content,
        slots: Vec::new(),
        scroll: None,
        track: Track::default(),
        total: items.len(),
        hot: None,
        heat: if pointer.is_some() { 255 } else { 0 },
        paint: TransitionPaint {
            closed: if collapsed { 255 } else { 0 },
            empty: if !collapsed && items.is_empty() {
                255
            } else {
                0
            },
            ..TransitionPaint::default()
        },
    };
    if let Some(table) = frame.details() {
        frame.content.top += details::heading(s, dpi).min(h(content).saturating_sub(1).max(0));
        if table.limit > 0 {
            frame.content.bottom -= dp(12).min((h(frame.content) - 1).max(0));
        }
    }
    if !collapsed && w(frame.content) > 0 && h(frame.content) > 0 && !items.is_empty() {
        if let Some(cell) = cell {
            frame.box_items(items, first, pointer, cell);
        } else {
            frame.dock_items(items, first);
        }
    }
    let cap = w(frame.bounds).min(h(frame.bounds)) / 2;
    frame.radius = if collapsed {
        cap
    } else {
        dp(s.radius).min(cap)
    };
    frame.header(panel);
    frame
}

impl PanelFrame {
    /// Grow away from the rail. The hand, title and controls stay put, even
    /// on a bottom Dock. Use the current page and viewport without scrolling
    /// it or changing the Shell request size. A very small screen keeps the
    /// compact form rather than painting a partial icon over the controls.
    pub(super) fn peek(&mut self, m: &Monitor, panel: &Panel, items: &[usize], first: usize) {
        let dp = |n| px(self.dpi, n);
        let rail = self.grip;
        let below = m.work.bottom - rail.bottom;
        let above = rail.top - m.work.top;
        let padding = dp(9);
        let size = dp(32)
            .min(below.max(above) - padding)
            .min(w(rail) - 2 * padding);
        if size < dp(16).max(1) || items.is_empty() {
            return;
        }
        let depth = size + padding;
        let y = if below >= depth {
            self.bounds.bottom += depth;
            rail.bottom
        } else {
            self.bounds.top -= depth;
            rail.top - size
        };
        self.radius = self.radius.min(dp(14));
        self.content = rect(rail.left + padding, y, w(rail) - 2 * padding, size);
        let gap = dp(10);
        let stride = size + gap;
        let count = ((w(self.content) + gap) / stride) as usize;
        let first = first.min(items.len() - 1);
        let mut count = count.min(items.len() - first);
        if self.style.layout == Layout::Grid {
            // Share the first row only: a fifth thumbnail travelling to the
            // next row's first column would cross its neighbours on open.
            let cell = BoxCell::new(self.style, self.dpi);
            let width =
                w(bounds(panel, &panel.placement, m, false, items.len())) - 2 * cell.padding.0;
            count = count.min(cell.columns(width, dp(self.style.gap)));
        }
        let x = self.content.left + (w(self.content) + gap - count as i32 * stride) / 2;
        for (i, &id) in items[first..first + count].iter().enumerate() {
            let icon = rect(x + i as i32 * stride, y, size, size);
            self.add(id, first + i, icon, icon, None);
        }
        self.paint.peek = std::mem::take(&mut self.slots);
    }

    fn add(&mut self, id: usize, index: usize, cell: Rect, icon: Rect, label: Option<Rect>) {
        self.slots.push(Slot {
            id,
            panel: self.id,
            tab: self.active,
            index,
            dpi: self.dpi,
            // Custom artwork's decoder accepts at most 1024 physical pixels.
            // Only bound the cached source; the painted lens keeps its size.
            image_size: px(
                self.dpi,
                (self.style.icon_size * (100 + self.style.zoom) + 99) / 100,
            )
            .clamp(1, 1024),
            bounds: cell,
            icon,
            label,
            alpha: 255,
            lens_rank: u32::MAX,
        });
    }

    fn box_items(
        &mut self,
        items: &[usize],
        first: Offset,
        pointer: Option<Point>,
        metrics: BoxCell,
    ) {
        let s = self.style;
        let list = s.layout.list();
        let r = self.content;
        let table = self.details();
        let column_gap = px(self.dpi, if table.is_some() { s.gap / 4 } else { s.gap });
        // The same track handles rows and columns: its group size is
        // the number of items perpendicular to the scrolling direction.
        let across = s.layout == Layout::Columns;
        let columns = if list {
            1
        } else {
            metrics.columns(w(r), column_gap)
        };
        let cell_h = metrics.height.min(h(r));
        let gap = scroll_gap(column_gap, h(r), cell_h, metrics.nominal);
        // A full zoomed row may exceed the monitor. The track and the
        // visible cells must still agree, especially at the final detent.
        let (stride, cell_w, length) = if across {
            let rows = ((h(r) + gap) / (cell_h + gap)).max(1) as usize;
            let preferred = metrics.width.max(px(self.dpi, 148));
            let visible = ((w(r) + column_gap) / (preferred + column_gap)).max(1);
            let width = (w(r) + column_gap) / visible - column_gap;
            self.track(first, rows, width + column_gap, column_gap);
            (rows, width, w(r))
        } else {
            self.track(first, columns, cell_h + gap, gap);
            (
                columns,
                (w(r) + column_gap) / columns as i32 - column_gap,
                h(r),
            )
        };
        let (first, delta, count) = self.track.window(length);
        let caption = if metrics.caption < cell_h {
            metrics.caption
        } else {
            0
        };
        let zone = cell_h - caption;
        let image_w = if let Some(t) = &table {
            if !s.columns.shows(Sort::Name) {
                t.split() - r.left
            } else {
                metrics
                    .image_column
                    .min((t.split() - r.left - px(self.dpi, 40)).max(1))
            }
        } else if list {
            // The screen can be narrower than the requested zoom. Preserve
            // the name column before spending spare width on magnification.
            let text = metrics.width - metrics.image_column;
            metrics
                .image_column
                .min((cell_w - text).max(metrics.nominal))
                .min(cell_w)
        } else {
            cell_w
        };
        for (local, &id) in items.iter().skip(first).take(count).enumerate() {
            let (major, minor) = ((local / stride) as i32, (local % stride) as i32);
            let (x, y) = if across {
                (
                    major * (cell_w + column_gap) - delta,
                    minor * (cell_h + gap),
                )
            } else {
                (
                    minor * (cell_w + column_gap),
                    major * (cell_h + gap) - delta,
                )
            };
            let cell = rect(r.left + x, r.top + y, cell_w, cell_h);
            if !r.overlaps(cell) {
                continue;
            }
            let hot = pointer.is_some_and(|p| r.contains(p) && cell.contains(p));
            let size = if hot { metrics.zoomed } else { metrics.nominal };
            let size = size.min(image_w).min(zone).max(1);
            let x = cell.left + image_w / 2 - size / 2;
            let y = cell.top + zone / 2 - size / 2;
            let icon = rect(x, y, size, size);
            let label = if list
                && table
                    .as_ref()
                    .map_or(s.labels, |_| s.columns.shows(Sort::Name))
            {
                let left = cell.left + image_w + px(self.dpi, 4);
                let right = table
                    .as_ref()
                    .map_or(cell.right, |t| t.split() - px(self.dpi, 8));
                (left < right).then(|| rect(left, cell.top, right - left, cell_h))
            } else if caption > 0 {
                Some(rect(
                    cell.left,
                    cell.bottom - metrics.line,
                    cell_w,
                    metrics.line,
                ))
            } else {
                None
            };
            self.add(id, first + local, cell, icon, label);
        }
    }

    pub fn lens_footprint(&self, s: &Slot) -> Rect {
        let pad = px(
            self.dpi,
            self.style.gap.min(if self.style.labels { 8 } else { 10 }),
        ) / 2;
        inset(s.icon, -pad, -pad)
    }

    /// Track the same projected items as hit testing. A small attraction
    /// inside each cell keeps focus centred; gaps blend between neighbours.
    pub(super) fn lens(&self, pointer: Point) -> Option<Rect> {
        let horizontal = self.horizontal();
        let axis = |p: Point| if horizontal { p.x } else { p.y };
        let pick = |s: &Slot| self.lens_footprint(s);
        let point = axis(pointer);
        let mut it = self.slots.iter();
        let mut last = it.next()?;
        // Dock cells span the cross axis. Include internal gaps, not the
        // empty margins before the first or after the last visible cell.
        let end = self.slots.last()?.bounds;
        let strip = Rect {
            right: end.right,
            bottom: end.bottom,
            ..last.bounds
        };
        if !strip.contains(pointer) {
            return None;
        }
        for slot in it {
            let a = axis(center(last.icon));
            let b = axis(center(slot.icon));
            if point <= b {
                let t = (f64::from(point - a) / f64::from((b - a).max(1))).clamp(0., 1.);
                return Some(pick(last).interpolate(pick(slot), t * t * (3. - 2. * t)));
            }
            last = slot;
        }
        Some(pick(last))
    }

    /// Magnify artwork only. A partially scrolled item must never reappear
    /// outside the clipping plane just because the pointer is near an end.
    pub fn lifted(&self, s: &Slot) -> bool {
        !self.collapsed
            && !self.paint.scrolling
            && self.style.layout == Layout::Dock
            && w(s.icon) > px(self.dpi, self.style.icon_size)
            && s.interactive()
            && self.paint.closed == 0
    }

    pub fn visual_bounds(&self) -> Rect {
        let area = self
            .paint
            .lens
            .map_or(self.bounds, |(r, _)| self.bounds.enclosing(r));
        self.slots
            .iter()
            .filter(|s| self.lifted(s))
            .fold(area, |area, s| area.enclosing(self.lens_footprint(s)))
    }

    pub(super) fn magnify(&mut self, pointer: Point, work: Rect) {
        let vertical = self.style.edge.vertical();
        let motion = self.design.panel_motion();
        for slot in &mut self.slots {
            let rest = slot.icon;
            if self.content.intersection(rest) != Some(rest) {
                continue;
            }
            let c = center(rest);
            let distance = if vertical {
                pointer.y - c.y
            } else {
                pointer.x - c.x
            };
            let mut area = work;
            if vertical && slot.label.is_some() {
                area.top = area.top.max(slot.bounds.top);
            }
            slot.icon = lifted_icon(rest, distance, self.style, self.dpi, area, motion);
            if slot.icon != rest {
                slot.lens_rank = distance.unsigned_abs() * 2 / self.track.step as u32;
            }
        }
    }

    fn dock_items(&mut self, items: &[usize], first: Offset) {
        let s = self.style;
        let vertical = s.edge.vertical();
        let dpi = self.dpi;
        let dp = |n| px(dpi, n);
        let r = self.content;
        let axis = if vertical { h(r) } else { w(r) };
        let (width, height, line) = dock_cell(s, self.dpi);
        let width = width.min(w(r));
        let height = height.min(h(r));
        let line = if line < height { line } else { 0 };
        let base = dp(s.icon_size).min(w(r)).min(h(r) - line).max(1);
        let cell = if vertical { height } else { width };
        let gap = scroll_gap(dp(s.gap), axis, cell, base);
        let step = cell + gap;
        let margin = self.track(first, 1, step, gap);
        let (first, delta, count) = self.track.window(axis);
        let start = (if vertical { r.top } else { r.left }) + margin - delta;
        for (local, &id) in items.iter().skip(first).take(count).enumerate() {
            let pos = start + local as i32 * step;
            let cell = if vertical {
                rect(r.left, pos, w(r), height)
            } else {
                rect(pos, r.top, width, h(r))
            };
            if !r.overlaps(cell) {
                continue;
            }
            let x = center(cell).x;
            let top = if vertical && line != 0 {
                cell.bottom - line - base
            } else {
                cell.top + (h(cell) - line) / 2 - base / 2
            };
            let rest = rect(x - base / 2, top, base, base);
            let label =
                (line > 0).then(|| rect(cell.left, rest.bottom + dp(4), w(cell), line - dp(4)));
            self.add(id, first + local, cell, rest, label);
        }
    }
}

// Do not let a scroll stop in a completely empty viewport. Even if the
// gap and both cells' unused zoom margins align, keep artwork in reach.
fn scroll_gap(requested: i32, viewport: i32, cell: i32, icon: i32) -> i32 {
    requested.min(viewport - cell + (icon.min(cell) / 2))
}

// The name column is a typographic measure. Neither zoom nor the current
// string participates in capacity, image centres or the label baseline.
fn dock_cell(s: Style, dpi: u32) -> (i32, i32, i32) {
    let dp = |v| px(dpi, v);
    let base = dp(s.icon_size);
    let line = if s.labels { dp(label_height(s) + 4) } else { 0 };
    let width = if s.labels {
        base.max(dp(6 * s.font_size))
    } else {
        base
    };
    // In a column the preceding name occupies the very space borrowed
    // by a growing icon. Keep a permanent headroom above the image.
    let headroom = if s.labels && s.edge.vertical() {
        (base * s.zoom + 50) / 100
    } else {
        0
    };
    (width, base + headroom + line, line)
}

// Motion lab #14. Distance is always measured on the resting axis.
// Reflect the bottom anchor for a dock pinned to another monitor edge.
fn lifted_icon(
    rest: Rect,
    distance: i32,
    s: Style,
    dpi: u32,
    work: Rect,
    motion: ui_core::PanelMotion,
) -> Rect {
    let radius = if s.lens_radius > 0 {
        s.lens_radius
    } else {
        motion.lens_radius_dip
    };
    let d = f64::from(distance) / f64::from(px(dpi, radius).max(1));
    let focus = (-d * d).exp();
    let gain = f64::from(s.zoom) * focus / 100.;
    let size = (f64::from(w(rest)) * (1. + gain)).round() as i32;
    let size = size.min(w(work)).min(h(work));
    let size = if s.labels {
        size.min(rest.bottom - work.top)
    } else {
        size
    };
    if size <= w(rest) {
        return rest;
    }
    let lift = if s.lens_lift >= 0 {
        f64::from(px(dpi, s.lens_lift)) * focus
    } else {
        f64::from(px(dpi, motion.lens_lift_dip)) * gain
    }
    .round() as i32;
    let c = center(rest);
    let (x, y) = match s.edge {
        Edge::Left if s.labels => (rest.left + lift, rest.bottom - size),
        Edge::Right if s.labels => (rest.right - lift - size, rest.bottom - size),
        _ if s.labels => (c.x - size / 2, rest.bottom - lift - size),
        Edge::Top => (c.x - size / 2, rest.top + lift),
        Edge::Left => (rest.left + lift, c.y - size / 2),
        Edge::Right => (rest.right - lift - size, c.y - size / 2),
        Edge::Bottom | Edge::Free => (c.x - size / 2, rest.bottom - lift - size),
    };
    rect(
        x.clamp(work.left, work.right - size),
        y.clamp(work.top, work.bottom - size),
        size,
        size,
    )
}

/// An independent directory viewport; indices are local to its listing,
/// never passed through desktop selection or the membership journal.
impl PanelFrame {
    pub fn files(&self, order: &[usize], offset: i64, pan: i32, pointer: Option<Point>) -> Self {
        let mut f = self.clone();
        f.total = order.len();
        f.slots.clear();
        f.paint.slots.clear();
        f.paint.peek.clear();
        f.paint.empty = 0;
        f.paint.lens = None;
        f.paint.turn_left = None;
        f.scroll = None;
        f.pan = pan;
        f.track = Track::default();
        if f.collapsed {
            return f;
        }
        f.nav_height = px(f.dpi, 30).min((h(f.content) - px(f.dpi, 18)).max(0));
        f.content.top += f.nav_height;
        if !order.is_empty() && h(f.content) > 0 && w(f.content) > 0 {
            let first = Offset {
                index: 0,
                remainder: offset.max(0),
            };
            if f.style.layout == Layout::Dock {
                f.dock_items(order, first);
            } else {
                f.box_items(order, first, pointer, BoxCell::new(f.style, f.dpi));
            }
        }
        f.hot = pointer.and_then(|p| f.hit(p)).map(|h| h.part);
        f
    }

    pub fn file_bar(&self) -> Rect {
        rect(
            self.content.left,
            self.grip.bottom,
            w(self.content),
            self.nav_height,
        )
    }

    pub fn file_offset(&self) -> (i64, i64) {
        (self.track.position, self.track.limit)
    }

    pub fn file_scroll_to(&self, index: usize) -> i64 {
        let track = self.track;
        if track.columns == 0 {
            return 0;
        }
        let length = if self.horizontal() {
            w(self.content)
        } else {
            h(self.content)
        };
        let start = index as i64 / track.columns as i64 * i64::from(track.step) * 120;
        let end = start + i64::from(track.step - length) * 120;
        track.position.clamp(end.min(start), start).min(track.limit)
    }
}
