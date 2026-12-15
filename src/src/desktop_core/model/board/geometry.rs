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
            .collect();
        self.region(rect.intersection(self.grip)?, above, &blocked)
    }

    pub(super) fn item_target(&self, slot: &Slot, above: &[Self], moving: bool) -> Option<Target> {
        let view = self.viewport()?;
        let mut blocked = Vec::new();
        let mut padding = Vec::new();
        if self.grip.overlaps(view) {
            blocked.push(self.grip);
        }
        // Resting cells are disjoint. During a scroll only competing artwork
        // can beat artwork; padding never does. Match part's tie-break order.
        if moving {
            let area = slot.bounds.enclosing(slot.icon);
            for other in &self.slots {
                if !other.interactive()
                    || other.id == slot.id
                    || !area.overlaps(other.bounds.enclosing(other.icon))
                {
                    continue;
                }
                if other.priority() > slot.priority() {
                    blocked.extend(other.artwork().filter(|r| area.overlaps(*r)));
                    padding.push(other.bounds);
                } else {
                    padding.extend(other.artwork().filter(|r| area.overlaps(*r)));
                }
            }
        }
        let mut regions = slot
            .artwork()
            .filter_map(|r| self.region(r.intersection(view)?, above, &blocked));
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
        let face = self.contour();
        let d = self.resize_inset();
        let mut r = self.bounds.intersection(r)?;
        r.top = r.top.max(self.bounds.top + d);
        r.bottom = r.bottom.min(self.bounds.bottom - d);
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
            && above.iter().all(|p| !p.bounds.overlaps(r))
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
            let masks = above.iter().filter_map(|p| p.contour().span(y)).chain(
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

    pub fn hit(&self, p: Point) -> Option<Hit> {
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
    let centre = icon.middle();
    if !icon.contains(centre) {
        return false;
    }
    over.iter().all(|p| !p.contour().contains(centre))
        || (icon.top..icon.bottom).any(|y| {
            let masks = over.iter().filter_map(|p| p.contour().span(y));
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
        design: Design::default(),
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
            let width = w(bounds(panel, &panel.placement, m, false)) - 2 * cell.padding.0;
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
        let columns = if list { 1 } else { metrics.columns(w(r), gap) };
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

    pub fn lens_footprint(&self, s: &Slot) -> Rect {
        let pad = px(self.dpi, self.style.gap.min(10)) / 2;
        let inner = px(self.dpi, 1).max(1);
        let cross = if self.horizontal() {
            h(self.content)
        } else {
            w(self.content)
        };
        let pad = pad.min((cross - w(s.icon)) / 2 - inner).max(0);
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
