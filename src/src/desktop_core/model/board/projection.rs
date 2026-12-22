//! A monitor change only projects the preferred DIP placement. Neither the
//! old physical frame nor a temporary adjustment becomes the next reference.
use super::*;
use crate::shelf::placement::Area;
use geometry::{dip, h, px, rect, w};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(super) struct Projection {
    preferred: Rect,
    visible: Rect,
    folded: Rect,
}

impl Projection {
    pub(super) fn bounds(&self, folded: bool) -> Rect {
        if folded { self.folded } else { self.visible }
    }

    // The collapsed rail is the expanded panel's handle, not another
    // independently centred window. Keep it attached after a temporary move.
    fn align(&mut self, panel: &mut Panel, m: &Monitor, total: usize) {
        let r = self.visible;
        panel.anchor.adjustment = (r != self.preferred).then_some((self.preferred, r));
        let rail = geometry::bounds(panel, &panel.placement, m, true, total);
        let x = if edge(panel) == Edge::Right {
            r.right - w(rail)
        } else {
            r.left
        };
        let y = if edge(panel) == Edge::Bottom {
            r.bottom - h(rail)
        } else {
            r.top
        };
        self.folded = rect(
            x.clamp(m.work.left, m.work.right - w(rail)),
            y.clamp(m.work.top, m.work.bottom - h(rail)),
            w(rail),
            h(rail),
        );
        panel.anchor.origin = (m.id == panel.placement.screen).then(|| Point {
            x: dip(m.dpi, r.left - m.work.left),
            y: dip(m.dpi, r.top - m.work.top),
        });
    }
}

fn edge(panel: &Panel) -> Edge {
    if panel.style.layout == Layout::Dock {
        panel.style.edge
    } else {
        Edge::Free
    }
}

// One default icon's distance from a work-area edge counts as a margin.
// Elsewhere preserve the relative centre, not the top-left or the spare
// space. Measure real fitted content on both displays before rounding once.
fn axis(
    start: i32,
    length: i32,
    extent: i32,
    next_length: i32,
    next_extent: i32,
    dpi: u32,
    next_dpi: u32,
) -> i32 {
    let end = extent - start - length;
    let free = next_extent - next_length;
    let offset = if start.min(end) <= px(dpi, 48) {
        let gap = (f64::from(start.min(end)) * f64::from(next_dpi) / f64::from(dpi)).round() as i32;
        if start <= end { gap } else { free - gap }
    } else {
        let center = (f64::from(start) + f64::from(length) / 2.) / f64::from(extent);
        (center * f64::from(next_extent) - f64::from(next_length) / 2.).round() as i32
    };
    offset.clamp(0, free)
}

fn project(panel: &Panel, from: &Monitor, to: &Monitor, total: usize) -> Rect {
    let bounds = |m| geometry::bounds(panel, &panel.placement, m, false, total);
    let before = bounds(from);
    let target = bounds(to);
    let edge = edge(panel);
    let x = if edge.vertical() {
        target.left
    } else {
        to.work.left
            + axis(
                before.left,
                w(before),
                w(from.work),
                w(target),
                w(to.work),
                from.dpi,
                to.dpi,
            )
    };
    let y = if matches!(edge, Edge::Top | Edge::Bottom) {
        target.top
    } else {
        to.work.top
            + axis(
                before.top,
                h(before),
                h(from.work),
                h(target),
                h(to.work),
                from.dpi,
                to.dpi,
            )
    };
    rect(x, y, w(target), h(target))
}

impl Board {
    // A remembered adjustment is eligible only while its preferred frame
    // is still exact. project_placements checks that after fitting the
    // current style and live contents, just as on a normal rebind.
    pub(super) fn restore_adjustments(&mut self, saved: &Workspace) {
        self.projected.clear();
        for panel in &saved.panels {
            let Some((preferred, visible)) = panel.anchor.adjustment else {
                continue;
            };
            if self.monitors.iter().any(|m| {
                m.work.left <= visible.left
                    && visible.right <= m.work.right
                    && m.work.top <= visible.top
                    && visible.bottom <= m.work.bottom
                    && m.work.left <= preferred.left
                    && preferred.right <= m.work.right
                    && m.work.top <= preferred.top
                    && preferred.bottom <= m.work.bottom
            }) {
                self.projected.insert(
                    panel.id,
                    Projection {
                        preferred,
                        visible,
                        folded: visible,
                    },
                );
            }
        }
    }

    pub(in crate::model) fn change_displays(
        &mut self,
        monitors: &[Monitor],
    ) -> Option<BTreeMap<PanelId, Rect>> {
        if !self.enabled || self.monitors == monitors {
            return None;
        }
        let before = self.frames.iter().map(|f| (f.id, f.bounds)).collect();
        self.monitors = monitors.to_vec();
        self.workspace.observe(monitors);
        self.projected.clear();
        Some(before)
    }

    pub(in crate::model) fn has_projection(&self) -> bool {
        !self.projected.is_empty()
    }

    /// Not on the animation/hover path. A fold timer can switch between
    /// both forms without moving the placement or consulting the desktop.
    pub(super) fn project_placements(&mut self) {
        let mut previous = std::mem::take(&mut self.projected);
        for i in 0..self.workspace.panels.len() {
            let area = self.workspace.basis(&self.workspace.panels[i]);
            let panel = &mut self.workspace.panels[i];
            panel.anchor.origin = None;
            panel.anchor.adjustment = None;
            let Some(area) = area else { continue };
            let Some(m) = self
                .monitors
                .iter()
                .find(|m| m.id == panel.placement.screen)
                .or_else(|| self.monitors.first())
            else {
                continue;
            };
            if Area::of(m) == area && m.id == panel.placement.screen {
                continue;
            }
            let from = Monitor {
                id: String::new(),
                work: rect(0, 0, area.width, area.height),
                dpi: area.dpi,
            };
            let total = self.bindings.indices(panel.active).len();
            let preferred = project(panel, &from, m, total);
            let mut projection = previous
                .remove(&panel.id)
                .filter(|p| p.preferred == preferred)
                .unwrap_or(Projection {
                    preferred,
                    visible: preferred,
                    folded: preferred,
                });
            projection.align(panel, m, total);
            self.projected.insert(panel.id, projection);
        }
    }

    // Only new occlusions count: preserve intentional overlaps, ignore
    // reserved cells of bound items, and never touch the icon home or DIP
    // placement. The adjustment survives animation and ordinary relists.
    pub(in crate::model) fn clear_new_covers(
        &mut self,
        before: &BTreeMap<PanelId, Rect>,
        icons: &[(Rect, Option<Point>)],
    ) {
        let mut changed = false;
        let mut occupied: Vec<_> = self.frames.iter().map(|f| f.bounds).collect();
        for (index, frame) in self.frames.iter().enumerate() {
            let Some(projection) = self.projected.get_mut(&frame.id) else {
                continue;
            };
            let current = projection.visible;
            let previous = before.get(&frame.id);
            let new_icon = |&(icon, old): &(Rect, Option<Point>)| {
                // A clipped label is not consent to cover the image itself.
                (!old
                    .zip(previous)
                    .is_some_and(|(center, p)| p.contains(center)))
                .then_some(icon)
            };
            if !icons
                .iter()
                .filter_map(new_icon)
                .any(|r| current.overlaps(r))
            {
                continue;
            }
            let Some(m) = self
                .monitors
                .iter()
                .find(|m| m.work.contains(current.middle()))
            else {
                continue;
            };
            let panel = self.workspace.panel_mut(frame.id).expect("live frame");
            let obstacles = icons
                .iter()
                .filter_map(new_icon)
                .chain(
                    occupied
                        .iter()
                        .copied()
                        .filter(|&r| !r.overlaps(current) && r != frame.bounds),
                )
                .filter(|&r| m.work.overlaps(r))
                .collect();
            if let Some(bounds) = nearest_vacancy(current, m.work, edge(panel), obstacles) {
                projection.visible = bounds;
                projection.align(panel, m, frame.total);
                occupied[index] = bounds;
                changed = true;
            }
        }
        if changed {
            self.refresh(true);
        }
    }
}

// For a fixed y, merge the blocked x intervals and try the nearest point
// of each gap. A minimum is at the requested y or flush with a blocker.
fn nearest_vacancy(r: Rect, work: Rect, edge: Edge, mut obstacles: Vec<Rect>) -> Option<Rect> {
    let (width, height) = (w(r), h(r));
    let (left, right) = if edge.vertical() {
        (r.left, r.left)
    } else {
        (work.left, work.right - width)
    };
    let mut rows = vec![r.top];
    if !matches!(edge, Edge::Top | Edge::Bottom) {
        for block in &obstacles {
            rows.extend(
                [block.top - height, block.bottom]
                    .into_iter()
                    .filter(|&y| y >= work.top && y <= work.bottom - height),
            );
        }
        rows.sort_unstable_by_key(|&y| (r.top.abs_diff(y), y));
        rows.dedup();
    }
    obstacles.sort_unstable_by_key(|b| b.left);
    let mut best = None;
    let mut cost = i64::MAX;
    for top in rows {
        let dy2 = i64::from(r.top.abs_diff(top)).pow(2);
        if dy2 >= cost {
            break;
        }
        let intervals = obstacles
            .iter()
            .filter(|b| b.bottom > top && b.top < top + height)
            .map(|b| (b.left - width, b.right))
            .chain([(right, right)]);
        let mut start = left;
        for (limit, end) in intervals {
            if start <= limit {
                let x = r.left.clamp(start, limit.min(right));
                let distance = dy2 + i64::from(r.left.abs_diff(x)).pow(2);
                if distance < cost {
                    cost = distance;
                    best = Some(rect(x, top, width, height));
                }
            }
            start = start.max(end);
            if start > right {
                break;
            }
        }
    }
    best
}
