//! One paint-only caption above the stack. Its footprint participates in
//! damage, never in panel hit testing, accessibility or drop targeting.
use super::*;
use crate::shelf::Edge;
use std::sync::Arc;

pub(super) struct Tooltip {
    pub bounds: Rect,
    mask: Arc<Image>,
    fill: u32,
    edge: u32,
    dpi: u32,
}

impl PartialEq for Tooltip {
    fn eq(&self, other: &Self) -> bool {
        self.bounds == other.bounds
            && self.dpi == other.dpi
            && self.fill == other.fill
            && self.edge == other.edge
            && (Arc::ptr_eq(&self.mask, &other.mask)
                || (self.mask.w == other.mask.w && self.mask.data == other.mask.data))
    }
}

impl Tooltip {
    pub fn measure(
        desktop: &Desktop,
        projection: &Projection,
        cache: &mut typography::Cache,
    ) -> AppResult<Option<Self>> {
        if desktop.dragging() || desktop.board.capturing() || projection.hint.is_some() {
            return Ok(None);
        }
        for panel in projection.layers.iter().rev() {
            let f = &panel.frame;
            let Some(Part::Item(id)) = f.hot else {
                continue;
            };
            let show = if f.style.layout == Layout::Details {
                !f.style.columns.shows(crate::model::Sort::Name)
            } else {
                f.style.hover_labels && !f.style.labels
            };
            if !show {
                return Ok(None);
            }
            let Some(slot) = f.slots.iter().find(|s| s.id == id && s.interactive()) else {
                return Ok(None);
            };
            let name = if panel.navigation.is_some() {
                &panel.navigation.as_ref().unwrap().hover
            } else {
                desktop.display_name(id)
            };
            let d = |n| dp(f.dpi, n);
            let work = inset(desktop.screen(id).work, d(4));
            let limit = (w(work) - 2 * d(10) - 4).min(d(420));
            if limit <= 0 || name.is_empty() {
                return Ok(None);
            }
            let (fill, edge, ink) = match panel.colors.high {
                Some(c) => (c.window, c.text, c.text),
                None => {
                    let c = Palette::surface_style(f, panel.colors.dark).colors;
                    (
                        0xff000000 | c.paper,
                        0xff000000 | c.border,
                        0xff000000 | c.ink,
                    )
                }
            };
            cache.select(
                desktop.label_font(),
                f.design.definition().typography.family,
            );
            let mask = cache.tooltip(name, d(f.style.font_size), limit, ink)?;
            let width = (mask.w + 2 * d(9)).min(w(work));
            let height = (mask.h + 2 * d(4)).min(h(work));
            if height <= 0 {
                return Ok(None);
            }
            let r = f.lens_footprint(slot);
            let center = r.middle();
            let x = (center.x - width / 2).clamp(work.left, work.right - width);
            let y = (center.y - height / 2).clamp(work.top, work.bottom - height);
            let above = rect(x, r.top - d(6) - height, width, height);
            let below = rect(x, r.bottom + d(6), width, height);
            let left = rect(r.left - d(6) - width, y, width, height);
            let right = rect(r.right + d(6), y, width, height);
            let candidates = match f.style.edge {
                Edge::Top => [below, above, right, left],
                Edge::Left => [right, left, above, below],
                Edge::Right => [left, right, above, below],
                _ => [above, below, right, left],
            };
            let bounds = candidates
                .into_iter()
                .find(|&b| b.intersection(work) == Some(b))
                .unwrap_or_else(|| {
                    rect(
                        x,
                        above.top.clamp(work.top, work.bottom - height),
                        width,
                        height,
                    )
                });
            return Ok(Some(Self {
                bounds,
                mask,
                fill,
                edge,
                dpi: f.dpi,
            }));
        }
        Ok(None)
    }

    pub fn draw(&self, out: &mut Paint<'_>) {
        let r = self.bounds;
        if let Some(mut out) = out.clipped(r) {
            surface::ring(
                &mut out,
                r,
                dp(self.dpi, 7),
                self.fill,
                self.edge,
                dp(self.dpi, 1),
            );
            let m = &self.mask;
            out.image(
                m.view(),
                r.left + (w(r) - m.w) / 2,
                r.top + (h(r) - m.h) / 2,
                m.w,
                m.h,
                255,
            );
        }
    }
}
