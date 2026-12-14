//! DIP placement is durable. Viewport limits, monitor fallback and hover are not.
use super::*;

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
    Point {
        x: r.left + w(r) / 2,
        y: r.top + h(r) / 2,
    }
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
    fn new(s: Style, dpi: u32) -> Self {
        let dp = |v| px(dpi, v);
        let nominal = dp(s.icon_size);
        let zoomed = (nominal * (100 + s.zoom) + 50) / 100;
        let line = if s.labels { dp(s.font_size + 6) } else { 0 };
        let caption = if s.layout == Layout::Grid && s.labels {
            line + dp(2)
        } else {
            0
        };
        let image_column = (nominal + dp(8)).max(zoomed);
        let (width, height) = if s.layout == Layout::List {
            // Keep the whole text column still, even on a one-row list.
            let text = if s.labels {
                dp(12 + 2 * s.font_size)
            } else {
                0
            };
            (image_column + text, (nominal.max(line) + dp(6)).max(zoomed))
        } else {
            let text = if s.labels { dp(72) + dp(8) } else { 0 };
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

fn corner_inset(radius: i32, distance: i32) -> i32 {
    let d = radius - distance;
    if d <= 0 {
        0
    } else {
        let chord = (f64::from(radius).powi(2) - (f64::from(d) - 0.5).powi(2)).sqrt();
        radius - chord.round() as i32
    }
}

pub(super) fn minimum(panel: &Panel, dpi: u32) -> (i32, i32) {
    let s = panel.style;
    let cell = s.icon_size + 16 + if s.labels { s.font_size + 10 } else { 0 };
    let strip = rail(panel, false);
    let (x, y) = match s.layout {
        Layout::Dock if s.edge.vertical() => ((s.icon_size + 20).max(68), strip + cell.max(94)),
        Layout::Dock => (142, strip + cell - 4),
        Layout::Grid => (150, strip + cell.max(72)),
        Layout::List => (166, strip + s.icon_size.max(s.font_size) + 16),
    };
    let (width, height) = (px(dpi, x), px(dpi, y));
    if s.layout == Layout::Dock {
        return (width, height);
    }
    let cell = BoxCell::new(s, dpi);
    let (side, bottom) = cell.padding;
    (
        width.max(2 * side + cell.width),
        height.max(px(dpi, strip) + cell.height + bottom),
    )
}

pub(super) fn bounds(panel: &Panel, p: &Placement, m: &Monitor, folded: bool) -> Rect {
    let dpi = m.dpi;
    let work = m.work;
    let (min_w, min_h) = minimum(panel, dpi);
    let mut width = px(dpi, p.width).max(min_w);
    let mut height = px(dpi, p.height).max(min_h);
    if folded {
        width = width.clamp(px(dpi, 142), px(dpi, 224));
        height = px(dpi, rail(panel, true));
    }
    width = width.min(w(work));
    height = height.min(h(work));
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
    /// Horizontal span of pixel centres inside this rounded rectangle.
    fn span(&self, y: i32) -> (i32, i32) {
        let r = self.bounds;
        if !(r.top..r.bottom).contains(&y) {
            return (0, 0);
        }
        let inset = corner_inset(self.radius, (y - r.top).min(r.bottom - 1 - y));
        (r.left + inset, r.right - inset)
    }

    pub(crate) fn hit(&self, p: Point) -> Option<Hit> {
        if !self.bounds.contains(p) {
            return None;
        }
        let (left, right) = self.span(p.y);
        if !(left..right).contains(&p.x) {
            return None;
        }
        Some(Hit {
            panel: self.id,
            part: self.part(p),
        })
    }

    fn part(&self, p: Point) -> Part {
        let r = self.bounds;
        if !self.locked && !self.collapsed {
            let d = resize_band(self.dpi);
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
            let (l, rr) = self.span(p.y);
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
        if self.fold.is_some_and(|r| r.contains(p)) {
            return Part::Fold;
        }
        if self.more.is_some_and(|r| r.contains(p)) {
            return Part::More;
        }
        if let Some(tab) = self.tabs.iter().find(|t| t.bounds.contains(p)) {
            return Part::Tab(tab.id);
        }
        if self.grip.contains(p) {
            return Part::Grip;
        }
        if !self.collapsed
            && self.content.contains(p)
            && let Some(slot) = self
                .slots
                .iter()
                .filter(|s| s.interactive() && (s.bounds.contains(p) || s.icon.contains(p)))
                // Scrolling can superimpose two slots. Prefer the actual
                // image/text over cell padding, then opacity, then paint order.
                .max_by_key(|s| {
                    (
                        s.icon.contains(p) || s.label.is_some_and(|r| r.contains(p)),
                        s.alpha,
                    )
                })
        {
            return Part::Item(slot.id);
        }
        Part::Body
    }

    pub(super) fn horizontal(&self) -> bool {
        self.style.layout == Layout::Dock && !self.style.edge.vertical()
    }

    fn header(&mut self, panel: &Panel) {
        let s = self.style;
        let r = self.grip;
        let dp = |n| px(self.dpi, n);
        let controls = s.header != Header::None || self.collapsed;
        let size = (h(r) - dp(4)).clamp(1, dp(28).max(1));
        let margin = (self.radius / 2).max(dp(9)).min(w(r) / 5);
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

    fn thumb(&mut self, first: usize) {
        let n = self.slots.len();
        if n == 0 || self.total <= n {
            return;
        }
        let r = self.content;
        let horizontal = self.horizontal();
        let len = if horizontal { w(r) } else { h(r) };
        let size = ((len as usize * n / self.total) as i32)
            .max(px(self.dpi, 12))
            .min(len);
        let offset = ((len - size) as usize * first / (self.total - n)) as i32;
        let edge = px(self.dpi, 2).max(1);
        self.scroll = Some(if horizontal {
            rect(r.left + offset, self.bounds.bottom - 2 * edge, size, edge)
        } else {
            rect(self.bounds.right - 2 * edge, r.top + offset, edge, size)
        });
    }
}

pub(super) fn exposed(icon: Rect, over: &[PanelFrame]) -> bool {
    if over.iter().all(|p| !p.bounds.overlaps(icon)) {
        return true;
    }
    // Scan only overlapped icons. Two separate panels may jointly cover one.
    for y in icon.top..icon.bottom {
        let mut x = icon.left;
        while x < icon.right {
            let start = x;
            for p in over {
                let (left, right) = p.span(y);
                if left <= x && x < right {
                    x = right;
                }
            }
            if start == x {
                return true;
            }
        }
    }
    false
}

pub(super) fn project(
    panel: &Panel,
    m: &Monitor,
    items: &[usize],
    first: usize,
    pointer: Option<Point>,
    collapsed: bool,
    resize: Option<Rect>,
) -> PanelFrame {
    let s = panel.style;
    let dpi = m.dpi;
    let dp = |v| px(dpi, v);
    let r = resize.unwrap_or_else(|| bounds(panel, &panel.placement, m, collapsed));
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
        active: panel.active,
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
        total: items.len(),
        hot: None,
        heat: if pointer.is_some() { 255 } else { 0 },
    };
    if !collapsed && w(content) > 0 && h(content) > 0 && !items.is_empty() {
        if let Some(cell) = cell {
            frame.box_items(items, first, pointer, cell);
        } else {
            frame.dock_items(items, first, pointer, m.work);
        }
        if let Some(slot) = frame.slots.first() {
            frame.thumb(slot.index);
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
    fn add(&mut self, id: usize, index: usize, cell: Rect, icon: Rect, label: Option<Rect>) {
        self.slots.push(Slot {
            id,
            panel: self.id,
            tab: self.active,
            index,
            dpi: self.dpi,
            image_size: px(
                self.dpi,
                (self.style.icon_size * (100 + self.style.zoom) + 99) / 100,
            )
            .max(1),
            bounds: cell,
            icon,
            label,
            alpha: 255,
        });
    }

    fn box_items(
        &mut self,
        items: &[usize],
        first: usize,
        pointer: Option<Point>,
        metrics: BoxCell,
    ) {
        let s = self.style;
        let list = s.layout == Layout::List;
        let r = self.content;
        let gap = px(self.dpi, s.gap);
        let columns = if list {
            1
        } else {
            ((w(r) + gap) / (metrics.width + gap).max(1)).max(1) as usize
        };
        let rows = ((h(r) + gap) / (metrics.height + gap).max(1)).max(1) as usize;
        let row = (first / columns).min(items.len().div_ceil(columns).saturating_sub(rows));
        let first = row * columns;
        let cell_w = (w(r) + gap) / columns as i32 - gap;
        let cell_h = metrics.height.min(h(r));
        let caption = if metrics.caption < cell_h {
            metrics.caption
        } else {
            0
        };
        let zone = cell_h - caption;
        let image_w = if list {
            metrics.image_column.min(cell_w)
        } else {
            cell_w
        };
        for (local, &id) in items.iter().skip(first).take(columns * rows).enumerate() {
            let cell = rect(
                r.left + (local % columns) as i32 * (cell_w + gap),
                r.top + (local / columns) as i32 * (cell_h + gap),
                cell_w,
                cell_h,
            );
            let hot = pointer.is_some_and(|p| cell.contains(p));
            let size = if hot { metrics.zoomed } else { metrics.nominal };
            let size = size.min(image_w).min(zone).max(1);
            let x = cell.left + image_w / 2 - size / 2;
            let y = cell.top + zone / 2 - size / 2;
            let icon = rect(x, y, size, size);
            let label = if list && s.labels {
                let left = cell.left + image_w + px(self.dpi, 4);
                (left < cell.right).then(|| rect(left, cell.top, cell.right - left, cell_h))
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

    fn dock_items(&mut self, items: &[usize], first: usize, pointer: Option<Point>, work: Rect) {
        let s = self.style;
        let vertical = s.edge.vertical();
        let dp = |n| px(self.dpi, n);
        let gap = dp(s.gap);
        let line = if s.labels { dp(s.font_size + 8) } else { 0 };
        let r = self.content;
        let axis = if vertical { h(r) } else { w(r) };
        let base = dp(s.icon_size).min(w(r)).min(h(r) - line).max(1);
        let step = base + gap + if vertical { line } else { 0 };
        let zoom = base * s.zoom / 100;
        // Allocate enough space for the lens before calculating capacity.
        // Evaluate it against *resting* centres, never animated ones: the
        // pointer cannot move its own target and cause oscillation.
        let capacity = ((axis + gap - 2 * zoom) / step).max(1) as usize;
        let count = items.len().min(capacity);
        let first = first.min(items.len() - count);
        let start = if vertical { r.top } else { r.left };
        let rest = step * count as i32 - gap;
        let origin = start + (axis - rest) / 2;
        let pointer = pointer
            .filter(|p| p.y >= r.top)
            .map(|p| if vertical { p.y } else { p.x });
        let mut sizes = Vec::with_capacity(count);
        let mut spare = (axis - rest).max(0);
        let mut growth = 0;
        for i in 0..count {
            let center = origin + i as i32 * step + base / 2;
            let distance = pointer.map_or(2., |v| f64::from(v - center) / (1.72 * f64::from(step)));
            let weight = (1. - distance * distance).max(0.).powi(2);
            let extra = ((f64::from(zoom) * weight).round() as i32).min(spare);
            spare -= extra;
            growth = growth.max(extra);
            sizes.push(base + extra);
        }
        // Open inward when pinned to an edge. Keep the far edge anchored
        // and keep a free dock inside its work area.
        let left_or_top = matches!(s.edge, Edge::Top | Edge::Left);
        let (near, far) = if vertical {
            (self.bounds.left - work.left, work.right - self.bounds.right)
        } else {
            (self.bounds.top - work.top, work.bottom - self.bounds.bottom)
        };
        let growth = growth.min((near + far).max(0));
        let before =
            (if left_or_top { 0 } else { growth }).clamp((growth - far).max(0), near.max(0));
        if vertical {
            self.bounds.left -= before;
            self.bounds.right += growth - before;
            self.grip.left = self.bounds.left;
            self.grip.right = self.bounds.right;
            self.content.left -= before;
            self.content.right += growth - before;
        } else {
            self.bounds.top -= before;
            self.bounds.bottom += growth - before;
            self.grip = shift(self.grip, 0, -before);
            self.content.top -= before;
            self.content.bottom += growth - before;
        }
        let r = self.content;
        let used = sizes.iter().sum::<i32>()
            + gap * (count as i32 - 1)
            + if vertical { line * count as i32 } else { 0 };
        let mut pos = start + (axis - used) / 2;
        for (local, size) in sizes.into_iter().enumerate() {
            let (x, y, cell) = if vertical {
                let x = r.left + (w(r) - size) / 2;
                (x, pos, rect(r.left, pos, w(r), size + line))
            } else {
                let y = r.top + (h(r) - size - line) / 2;
                (pos, y, rect(pos, r.top, size, h(r)))
            };
            let icon = rect(x, y, size, size);
            let label = (line > 0).then(|| rect(cell.left, cell.bottom - line, w(cell), line));
            let index = first + local;
            self.add(items[index], index, cell, icon, label);
            pos += if vertical { h(cell) } else { w(cell) } + gap;
        }
    }
}
