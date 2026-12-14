//! The board owns placement, animation and interaction; this is a projection
//! of those exact physical pixels, not a second layout or another window.
use super::{
    AppResult, Contrast, Frame, HashMap, Image, Images, Layer, Paint, Rect, Scene, fade,
    intersection, over, text,
};
use crate::{
    model::{
        Desktop,
        board::{Hint, HintKind, PanelFrame, Part, Slot},
    },
    shelf::{Header, Layout, Material, Style},
};
use std::ops::Range;

mod chrome;
mod surface;
#[cfg(test)]
mod tests;
mod typography;

use surface::{Palette, dp, h, inset, rect, round, w};
use typography::Type;

struct Panel {
    frame: PanelFrame,
    items: Range<usize>,
}

#[derive(Default)]
pub(super) struct Projection {
    // A single flat frame array keeps Shell requests and serials in sync,
    // including slots still fading in with no actionable Desktop frame.
    pub(super) start: usize,
    layers: Vec<Panel>,
    hint: Option<Hint>,
}

impl Projection {
    pub(super) fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    pub(super) fn capture(
        desktop: &Desktop,
        frames: &mut Vec<Frame>,
        editing: Option<usize>,
    ) -> Self {
        let board = &desktop.board;
        if !board.enabled() || !desktop.view().visible {
            return Self {
                start: frames.len(),
                ..Self::default()
            };
        }
        let mut items: HashMap<_, _> = frames
            .extract_if(.., |f| !f.ghost && board.owner(f.id).is_some())
            .map(|f| (f.id, f))
            .collect();
        let start = frames.len();
        let mut layers = Vec::with_capacity(board.frames().len());
        for panel in board.frames() {
            let from = frames.len();
            for s in &panel.slots {
                let f = items.remove(&s.id).unwrap_or_else(|| Frame {
                    id: s.id,
                    dpi: s.dpi,
                    layer: Layer::Cell,
                    image_size: s.image_size,
                    bounds: s.bounds,
                    icon: s.icon,
                    label: s.label.unwrap_or_default(),
                    lines: if s.label.is_some() && editing != Some(s.id) {
                        vec![desktop.display_name(s.id).to_owned()]
                    } else {
                        Vec::new()
                    },
                    line_px: dp(s.dpi, panel.style.font_size),
                    checkbox: None,
                    clipped: false,
                    focused: false,
                    selected: false,
                    hot: false,
                    ghost: false,
                });
                frames.push(f);
            }
            layers.push(Panel {
                frame: panel.clone(),
                items: from..frames.len(),
            });
        }
        Self {
            start,
            layers,
            hint: board.hint().copied(),
        }
    }
}

fn extent(f: &PanelFrame) -> Rect {
    inset(f.bounds, -surface::penumbra(f))
}

// Only a changed stack needs identity matching (at most 128 panels). Repainting
// both footprints of a changed panel already covers its overlaps. Two unchanged
// panels can only affect their intersection, and only when their order flips.
fn restack(
    before: &[Panel],
    after: &[Panel],
    unchanged: impl Fn(&Panel, &Panel) -> bool,
    include: &mut impl FnMut(Rect),
) {
    let mut kept = Vec::new();
    for x in before {
        let footprint = extent(&x.frame);
        let Some((index, y)) = after
            .iter()
            .enumerate()
            .find(|(_, y)| x.frame.id == y.frame.id)
        else {
            include(footprint);
            continue;
        };
        if !unchanged(x, y) {
            include(footprint);
            include(extent(&y.frame));
            continue;
        }
        for &(previous, area) in &kept {
            if previous > index
                && let Some(overlap) = intersection(footprint, area)
            {
                include(overlap);
            }
        }
        kept.push((index, footprint));
    }
    for y in after {
        if !before.iter().any(|x| x.frame.id == y.frame.id) {
            include(extent(&y.frame));
        }
    }
}

pub(super) fn damage(old: &Scene, new: &Scene, include: &mut impl FnMut(Rect)) {
    let (a, b) = (&old.panels, &new.panels);
    let mut hint_changed = a.hint != b.hint;
    let unchanged = |x: &Panel, y: &Panel| {
        x.frame == y.frame
            && old.frames[x.items.clone()] == new.frames[y.items.clone()]
            && old.textures[x.items.clone()] == new.textures[y.items.clone()]
            && (old.focused == new.focused
                || !old.frames[x.items.clone()].iter().any(|f| f.focused))
    };
    // Keep ordinary animation and pointer motion allocation-free. The common
    // prefix stays below every panel in the suffix, even across a raise.
    for i in 0..a.layers.len().max(b.layers.len()) {
        let pair = (a.layers.get(i), b.layers.get(i));
        if let (Some(x), Some(y)) = pair
            && unchanged(x, y)
        {
            continue;
        }
        hint_changed = true;
        if let (Some(x), Some(y)) = pair
            && x.frame.id == y.frame.id
        {
            include(extent(&x.frame));
            include(extent(&y.frame));
        } else {
            restack(&a.layers[i..], &b.layers[i..], unchanged, include);
            break;
        }
    }
    if hint_changed {
        for hint in [a.hint, b.hint].into_iter().flatten() {
            include(hint.bounds);
            if let Some(r) = hint.marker {
                include(r);
            }
            if let Some((_, r)) = hint.ghost {
                include(r);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Cache {
    text: typography::Cache,
    // Reused, patch-sized foreground. Applying the contour *after* painting
    // clips labels, selection and entering content to the same rounded shape.
    scratch: Vec<u32>,
}

impl Cache {
    pub(super) fn paint(
        &mut self,
        out: &mut Paint<'_>,
        scene: &Scene,
        images: &Images,
    ) -> AppResult<()> {
        if scene.panels.is_empty() {
            return Ok(());
        }
        self.text.select(&scene.font);
        for panel in &scene.panels.layers {
            let f = &panel.frame;
            let Some(area) = intersection(extent(f), out.clip) else {
                continue;
            };
            let colors = Palette::new(f.style, scene.contrast);
            let inside = intersection(f.bounds, area).unwrap_or_default();
            self.scratch
                .resize(w(inside) as usize * h(inside) as usize, 0);
            let mut layer = Paint {
                data: &mut self.scratch,
                clip: inside,
                area: inside,
            };
            if inside != Rect::default() {
                surface::base(&mut layer, f, colors);
                chrome::header(&mut layer, &mut self.text, f, colors)?;
                if let Some(content) = intersection(f.content, inside) {
                    layer.clip = content;
                    if f.total == 0 && !f.collapsed {
                        chrome::empty(&mut layer, &mut self.text, f, colors)?;
                    }
                    let content_layer = Content {
                        panel: f,
                        colors,
                        scene,
                        images,
                    };
                    for (slot, frame) in f.slots.iter().zip(&scene.frames[panel.items.clone()]) {
                        if slot.alpha != 0
                            && (intersection(slot.bounds, content).is_some()
                                || intersection(slot.icon, content).is_some()
                                || slot
                                    .label
                                    .is_some_and(|r| intersection(r, content).is_some()))
                        {
                            content_layer.item(&mut layer, &mut self.text, slot, frame)?;
                        }
                    }
                    layer.clip = inside;
                }
                if let Some(r) = f.scroll {
                    round(
                        &mut layer,
                        r,
                        h(r).min(w(r)) / 2,
                        fade(colors.ink, 95 + u32::from(f.heat) / 3),
                    );
                }
            }
            surface::composite(out, &layer, area, f, colors);
        }
        if let Some(hint) = scene.panels.hint {
            chrome::hint(out, &mut self.text, scene, hint)?;
        }
        Ok(())
    }
}

struct Content<'a> {
    panel: &'a PanelFrame,
    colors: Palette,
    scene: &'a Scene,
    images: &'a Images,
}

impl Content<'_> {
    fn item(
        &self,
        out: &mut Paint<'_>,
        text: &mut typography::Cache,
        slot: &Slot,
        f: &Frame,
    ) -> AppResult<()> {
        let Self {
            panel,
            colors,
            scene,
            images,
        } = *self;
        let alpha = u32::from(slot.alpha);
        let focus = f.focused && scene.focused;
        let mark = f.selected || f.hot || focus;
        if mark {
            let radius = dp(slot.dpi, 10);
            let r = slot.bounds;
            let fill = if let Some(c) = scene.contrast {
                if f.selected { c.highlight } else { c.window }
            } else {
                fade(
                    colors.accent,
                    match (f.selected, f.hot) {
                        (true, true) => 93,
                        (true, false) => 65,
                        _ => 32,
                    },
                )
            };
            let edge = if let Some(c) = scene.contrast {
                if f.selected { c.active_text } else { c.text }
            } else {
                fade(
                    colors.active_ink,
                    if focus {
                        215
                    } else if f.selected {
                        128
                    } else {
                        0
                    },
                )
            };
            surface::ring(
                out,
                r,
                radius,
                fade(fill, alpha),
                fade(edge, alpha),
                dp(slot.dpi, 1),
            );
        }
        let image = images.peek(slot.id, slot.image_size);
        let opacity = if scene.cut.contains(&slot.id) {
            alpha * 107 / 255
        } else {
            alpha
        };
        surface::icon(out, image, slot.icon, opacity);
        if let Some(r) = slot.label
            && let Some(name) = f.lines.first()
        {
            let list = panel.style.layout == Layout::List;
            let ink = match scene.contrast {
                Some(c) if f.selected => Some(c.active_text),
                _ => colors.text(colors.ink),
            };
            let ty = Type::new(dp(slot.dpi, panel.style.font_size), ink);
            text.draw(
                out,
                r,
                name,
                Type {
                    left: list,
                    alpha,
                    ..ty
                },
            )?;
        }
        Ok(())
    }
}
