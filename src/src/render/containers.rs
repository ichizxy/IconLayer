//! The board owns placement, animation and interaction; this is a projection
//! of those exact physical pixels, not a second layout or another window.
use super::{
    AppResult, Canvas, Contrast, Frame, HashMap, Image, Images, Layer, Paint, Rect, Scene, fade,
    intersection, over, text,
};
use crate::{
    model::{
        Desktop,
        board::{Contact, Hint, HintKind, PanelFrame, Part, Slot, Transfer},
    },
    shelf::{Header, Layout, Material, Style},
};
use std::{cell::Cell, ops::Range};
#[cfg(test)]
use ui_core::Design;
use ui_core::budget::DESKTOP;
use ui_core::material::{Foreground, Surface};

mod chrome;
mod design;
mod frost;
mod liquid;
mod palette;
mod surface;
#[cfg(test)]
mod tests;
mod typography;

use palette::Palette;
use surface::{dp, h, inset, rect, round, w};
use typography::Type;

struct Panel {
    frame: PanelFrame,
    colors: Palette,
    surface: Surface,
    items: Range<usize>,
    // None: changing or uncached. Empty: admit on the next whole-pane paint.
    // Retain only the foreground; even on a hit, reapply light and contours.
    foreground: Cell<Option<Vec<u32>>>,
}

impl Panel {
    fn extent(&self) -> Rect {
        let body = self.surface.footprint();
        self.frame
            .paint
            .transfer
            .map_or(body, |s| super::enclosing(body, s.bounds))
    }
}

#[derive(Default)]
pub(super) struct Projection {
    // A single flat frame array keeps Shell requests and serials in sync,
    // including slots still fading in with no actionable Desktop frame.
    pub(super) start: usize,
    layers: Vec<Panel>,
    hint: Option<Hint>,
    contact: Option<Contact>,
    pressed: Option<usize>,
}

impl Projection {
    pub(super) fn glass(&self, bounds: Rect) -> impl Iterator<Item = Rect> + '_ {
        self.layers
            .iter()
            .filter_map(move |p| p.surface.filter_bounds()?.intersection(bounds))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    pub(super) fn capture(
        desktop: &Desktop,
        frames: &mut Vec<Frame>,
        editing: Option<usize>,
        contrast: Option<Contrast>,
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
            for s in panel.artwork() {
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
            let colors = Palette::for_panel(panel, contrast);
            layers.push(Panel {
                frame: panel.clone(),
                colors,
                surface: colors.surface(panel),
                items: from..frames.len(),
                foreground: Cell::default(),
            });
        }
        let pressed = desktop.pressed().filter(|id| {
            !desktop.dragging()
                && layers.iter().any(|p| {
                    p.colors.glass.is_some() && p.frame.artwork().any(|slot| slot.id == *id)
                })
        });
        Self {
            start,
            layers,
            hint: board.hint().copied(),
            contact: board.contact(),
            pressed,
        }
    }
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
        let footprint = x.extent();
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
            include(y.extent());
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
            include(y.extent());
        }
    }
}

pub(super) fn damage(old: &Scene, new: &Scene, include: &mut impl FnMut(Rect)) {
    let (a, b) = (&old.panels, &new.panels);
    if a.contact != b.contact {
        for c in [a.contact, b.contact].into_iter().flatten() {
            include(liquid::area(c));
        }
    }
    let mut hint_changed = a.hint != b.hint;
    // Scene::damage has already checked global inputs (font, cut, contrast).
    // Move the pixels only across the exact same match that skips UI damage.
    let retained = Cell::new(0);
    let unchanged = |x: &Panel, y: &Panel| {
        let same = x.frame == y.frame
            && (a.pressed == b.pressed
                || !x
                    .frame
                    .artwork()
                    .any(|s| Some(s.id) == a.pressed || Some(s.id) == b.pressed))
            && old.frames[x.items.clone()] == new.frames[y.items.clone()]
            && old.textures[x.items.clone()] == new.textures[y.items.clone()]
            && (old.focused == new.focused
                || !old.frames[x.items.clone()].iter().any(|f| f.focused));
        if same
            && new.wallpaper.is_some()
            && let Some(pixels) = DESKTOP.retain_foreground(retained.get(), y.frame.bounds)
            && y.surface.filter_bounds().is_some()
        {
            retained.set(pixels);
            y.foreground
                .set(Some(x.foreground.take().unwrap_or_default()));
        }
        same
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
            include(x.extent());
            include(y.extent());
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
    // Vertical mix of the filtered texels for one live scanline.
    light_row: Vec<u64>,
}

impl Canvas {
    // A settings change can arrive before WM_PAINT. Require an eligible
    // pane in the current projection as well as the retained raster.
    pub(crate) fn wallpaper_bounds_for(&self, desktop: &Desktop) -> Option<Rect> {
        let bounds = self.wallpaper_bounds()?;
        (desktop.view().visible
            && desktop.board.enabled()
            && desktop
                .board
                .frames()
                .iter()
                .any(|f| Palette::requests_blur(f) && f.bounds.intersection(bounds).is_some()))
        .then_some(bounds)
    }

    pub(super) fn paint_panels(
        &mut self,
        scene: &Scene,
        images: &Images,
        clip: Rect,
    ) -> AppResult<()> {
        if scene.panels.is_empty() {
            return Ok(());
        }
        let theme = scene.panels.layers[0].frame.design.definition();
        self.containers
            .text
            .select(&scene.font, theme.typography.family);
        let source = if self.preview.is_some() {
            Some(surface::Source::Preview)
        } else {
            scene.wallpaper.as_deref().map(surface::Source::Live)
        };
        let mut scratch = std::mem::take(&mut self.containers.scratch);
        for panel in &scene.panels.layers {
            let f = &panel.frame;
            if let Some(patch) = panel.surface.clip(clip) {
                let inside = patch.face.unwrap_or_default();
                let mut retained = panel.foreground.take();
                let (data, bounds, reuse) = match retained.as_mut() {
                    Some(data) if !data.is_empty() => (data, f.bounds, true),
                    Some(data) if inside == f.bounds => (data, inside, false),
                    _ => (&mut scratch, inside, false),
                };
                if !reuse {
                    data.clear();
                    data.resize(w(inside) as usize * h(inside) as usize, 0);
                    if patch.face.is_some() {
                        let mut layer = Paint::new(bounds, inside, data);
                        self.containers
                            .foreground(&mut layer, panel, scene, images)?;
                    }
                }
                patch.draw(
                    self,
                    source,
                    Foreground {
                        bounds,
                        pixels: data,
                    },
                );
                panel.foreground.set(retained);
            }
            if let Some(t) = f.paint.transfer.filter(|_| scene.contrast.is_none()) {
                let mut out = Paint::new(self.bounds, clip, self.dib.pixels());
                liquid::transfer(&mut out, &mut self.containers.text, f, t)?;
            }
        }
        self.containers.scratch = scratch;
        let mut out = Paint::new(self.bounds, clip, self.dib.pixels());
        if let Some(hint) = scene.panels.hint {
            chrome::hint(&mut out, &mut self.containers.text, scene, hint)?;
        }
        if let Some(c) = scene.panels.contact
            && scene.contrast.is_none()
            && scene.panels.hint.is_none_or(|h| h.ghost.is_none())
        {
            liquid::neck(&mut out, c, None);
        }
        Ok(())
    }
}

impl Cache {
    fn foreground(
        &mut self,
        layer: &mut Paint<'_>,
        panel: &Panel,
        scene: &Scene,
        images: &Images,
    ) -> AppResult<()> {
        let f = &panel.frame;
        let colors = panel.colors;
        chrome::header(layer, &mut self.text, f, colors)?;
        if let Some(mut viewport) = f.viewport().and_then(|r| layer.clipped(r)) {
            let layer = &mut viewport;
            let content = layer.clip();
            if colors.high.is_none() && f.design.panel_motion().magnetic {
                frost::lens(layer, f, colors);
            }
            if f.paint.empty != 0 {
                chrome::empty(layer, &mut self.text, f, colors, f.paint.empty.into())?;
            }
            let content_layer = Content {
                panel: f,
                colors,
                scene,
                images,
            };
            let slots = f.artwork();
            for (index, (slot, frame)) in slots.zip(&scene.frames[panel.items.clone()]).enumerate()
            {
                if slot.alpha != 0
                    && (intersection(colors.focus_ring(f, slot), content).is_some()
                        || intersection(slot.icon, content).is_some()
                        || slot
                            .label
                            .is_some_and(|r| intersection(r, content).is_some()))
                {
                    content_layer.item(layer, &mut self.text, slot, frame, index)?;
                }
            }
        }
        if let Some(r) = f.scroll {
            design::thumb(layer, f, colors, r);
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
        index: usize,
    ) -> AppResult<()> {
        let Self {
            panel,
            colors,
            scene,
            images,
        } = *self;
        // In high contrast switch the artwork atomically at the same
        // threshold as hit testing; don't dilute the user's contrast pair.
        let alpha = if colors.high.is_some() {
            if !slot.interactive() {
                return Ok(());
            }
            255
        } else {
            u32::from(slot.alpha)
        };
        let focus = f.focused && scene.focused;
        let mark = f.selected || f.hot || focus;
        let (icon, label) = (slot.icon, slot.label);
        if colors.glass.is_some() && (mark || scene.panels.pressed == Some(slot.id)) {
            let pressed = scene.panels.pressed == Some(slot.id);
            frost::mark(out, panel, colors, slot, f.selected, focus, pressed);
        } else if mark {
            let radius = design::radius(panel);
            let r = colors.focus_ring(panel, slot);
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
        let opacity = if scene.is_cut(slot.id) { 107 } else { 255 };
        if colors.high.is_none()
            && panel.design.panel_motion().rolling
            && let Some(face) = frost::turn(panel, index)
        {
            face.draw(out, image, opacity);
        } else {
            out.smooth_icon(image.view(), icon, alpha * opacity / 255);
        }
        if let Some(r) = label
            && let Some(name) = f.lines.first()
        {
            let list = panel.style.layout == Layout::List;
            let ink = match scene.contrast {
                Some(c) if f.selected => Some(c.active_text),
                _ => colors.text(colors.ink),
            };
            let ty = Type::new(dp(slot.dpi, panel.style.font_size), ink);
            // Keep captions on their baselines and never superimpose two names.
            let alpha = if panel.paint.closed != 0 || !panel.paint.slots.is_empty() {
                (alpha * 2).saturating_sub(255)
            } else {
                alpha
            };
            if alpha == 0 {
                return Ok(());
            }
            text.draw(
                out,
                r,
                name,
                Type {
                    center: if list { 0 } else { 255 },
                    alpha,
                    ..ty
                },
            )?;
        }
        Ok(())
    }
}
