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
mod details;
pub(super) mod directory;
mod frost;
mod liquid;
mod palette;
mod surface;
#[cfg(test)]
mod tests;
mod tooltip;
mod typography;

use palette::Palette;
use surface::{dp, h, inset, rect, round, w};
use tooltip::Tooltip;
use typography::Type;

struct Panel {
    frame: PanelFrame,
    colors: Palette,
    surface: Surface,
    items: Range<usize>,
    rows: Vec<details::Row>,
    navigation: Option<directory::Navigation>,
    /// Live slot indices in back-to-front order. Never reorder the tab,
    /// image serials, or the outgoing/incoming pairs of a rolling transfer.
    lifted: Vec<usize>,
    // None: changing or uncached. Empty: admit on the next whole-pane paint.
    // Retain only the foreground; even on a hit, reapply light and contours.
    foreground: Cell<Option<Vec<u32>>>,
}

impl Panel {
    fn extent(&self) -> Rect {
        let mut body = self
            .surface
            .footprint()
            .enclosing(self.frame.visual_bounds());
        if !self.lifted.is_empty()
            && let Some((lens, _)) = self.frame.paint.lens
        {
            // The magnetic highlight adds a one-DIP outer rim.
            body = body.enclosing(inset(lens, -dp(self.frame.dpi, 1).max(1)));
        }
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
    dragging: bool,
    tooltip: Option<Tooltip>,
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
        canvas: &mut Canvas,
    ) -> AppResult<Self> {
        let (editing, contrast) = (canvas.editing, canvas.contrast);
        let board = &desktop.board;
        if !board.enabled() || !desktop.view().visible {
            return Ok(Self {
                start: frames.len(),
                ..Self::default()
            });
        }
        let mut items: HashMap<_, _> = frames
            .extract_if(.., |f| !f.ghost && board.owner(f.id).is_some())
            .map(|f| (f.id, f))
            .collect();
        if desktop.dragging() {
            for f in frames
                .iter_mut()
                .filter(|f| f.ghost && board.owner(f.id).is_some())
            {
                // The grip follows the actual enlarged artwork. The resting
                // cell can be smaller; its stationary label stays at source.
                f.bounds = f.icon;
                f.lines.clear();
            }
        }
        let start = frames.len();
        let mut layers = Vec::with_capacity(board.frames().len());
        for panel in board.frames() {
            let from = frames.len();
            let view = canvas
                .directories
                .get(&panel.active)
                .filter(|v| v.frame.id == panel.id && !panel.collapsed);
            let panel = view.map_or(panel, |v| &v.frame);
            for s in panel.artwork() {
                if let Some(v) = view {
                    let mut file = v.cells[&s.id].frame.clone();
                    if editing == Some(super::Editing::Directory(panel.active, s.id)) {
                        file.lines.clear();
                    }
                    frames.push(file);
                    continue;
                }
                let f = items.remove(&s.id).unwrap_or_else(|| Frame {
                    id: s.id,
                    dpi: s.dpi,
                    layer: Layer::Cell,
                    image_size: s.image_size,
                    bounds: s.bounds,
                    icon: s.icon,
                    label: s.label.unwrap_or_default(),
                    lines: if s.label.is_some() && editing != Some(super::Editing::Desktop(s.id)) {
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
            let mut lifted: Vec<_> = panel
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| panel.lifted(s).then_some(i))
                .collect();
            lifted.sort_unstable_by_key(|&i| panel.slots[i].priority());
            layers.push(Panel {
                frame: panel.clone(),
                navigation: view.map(|v| v.navigation.clone()),
                colors,
                surface: colors.surface(panel),
                items: from..frames.len(),
                rows: if panel.details().is_some() {
                    panel
                        .artwork()
                        .map(|slot| {
                            if let Some(view) = view {
                                let file = &view.cells[&slot.id];
                                return details::Row::new(&file.item, file.size, None);
                            }
                            details::Row::new(
                                &desktop.layout_items()[slot.id],
                                board.folder_size(slot.id),
                                board.size_hint(slot.id),
                            )
                        })
                        .collect()
                } else {
                    Vec::new()
                },
                lifted,
                foreground: Cell::default(),
            });
        }
        let pressed = desktop.pressed().filter(|id| {
            !desktop.dragging()
                && layers.iter().any(|p| {
                    p.colors.glass.is_some() && p.frame.artwork().any(|slot| slot.id == *id)
                })
        });
        let mut projection = Self {
            start,
            layers,
            hint: board.hint().copied(),
            contact: board.contact(),
            pressed,
            dragging: desktop.dragging(),
            tooltip: None,
        };
        if editing.is_none() {
            projection.tooltip =
                Tooltip::measure(desktop, &projection, &mut canvas.containers.text)?;
        }
        Ok(projection)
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
    if a.tooltip != b.tooltip {
        for tip in [&a.tooltip, &b.tooltip].into_iter().flatten() {
            include(tip.bounds);
        }
    }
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
            && x.rows == y.rows
            && x.navigation == y.navigation
            && (a.dragging == b.dragging
                || !old.frames[x.items.clone()].iter().any(|f| f.selected))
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
    types: HashMap<String, String>,
    // Reused, patch-sized foreground. Applying the contour *after* painting
    // clips labels, selection and entering content to the same rounded shape.
    scratch: Vec<u32>,
    // Vertical mix of the filtered texels for one live scanline.
    light_row: Vec<u64>,
}

impl Canvas {
    pub(crate) fn shelf_part(
        &mut self,
        desktop: &Desktop,
        target: super::Editing,
        point: crate::model::Point,
    ) -> Option<crate::command::input::pointer::ShelfPart> {
        use crate::command::input::pointer::ShelfPart::*;
        let (panel, id, name) = match target {
            super::Editing::Desktop(id) => {
                let tab = desktop.board.owner(id)?;
                let panel = desktop
                    .board
                    .frames()
                    .iter()
                    .find(|p| p.active == tab && !p.collapsed)?;
                (panel, id, desktop.display_name(id))
            }
            super::Editing::Directory(tab, id) => {
                let view = self.directories.get(&tab)?;
                let name = view
                    .cells
                    .get(&id)?
                    .frame
                    .lines
                    .first()
                    .map_or("", String::as_str);
                (&view.frame, id, name)
            }
        };
        let slot = panel.slots.iter().find(|s| s.id == id)?;
        if slot.icon.contains(point) {
            return Some(Icon);
        }
        let Some(r) = slot.label.filter(|r| r.contains(point)) else {
            return Some(Space);
        };
        let colors = Palette::for_panel(panel, self.contrast);
        let text = &mut self.containers.text;
        text.select(
            desktop.label_font(),
            panel.design.definition().typography.family,
        );
        let ty = name_type(panel, slot, colors.text(colors.ink));
        let bounds = text.run(None, r, name, ty).ok()??;
        Some(if bounds.contains(point) { Name } else { Space })
    }

    /// Row editors follow the same physical name cell and typography as
    /// the painted label, whether its source is a shelf member or a directory.
    pub(crate) fn row_editor(
        &self,
        desktop: &Desktop,
        target: super::Editing,
    ) -> AppResult<Option<(Rect, text::Font)>> {
        let (panel, id) = match target {
            super::Editing::Desktop(id) => (
                desktop.board.owner(id).and_then(|tab| {
                    desktop
                        .board
                        .frames()
                        .iter()
                        .find(|p| p.active == tab && !p.collapsed)
                }),
                id,
            ),
            super::Editing::Directory(tab, id) => {
                let view = self
                    .directories
                    .get(&tab)
                    .filter(|v| v.cells.contains_key(&id))
                    .ok_or("请先滚动到所选项目")?;
                (Some(&view.frame), id)
            }
        };
        let Some(panel) = panel.filter(|p| p.style.layout.list()) else {
            return Ok(None);
        };
        let Some(slot) = panel.slots.iter().find(|s| s.id == id) else {
            return Ok(None);
        };
        let Some(label) = slot.label else {
            return Ok(None);
        };
        let viewport = panel.viewport().ok_or("请先滚动到所选项目")?;
        let mut cell = viewport.intersection(label).ok_or("请先滚动到所选名称")?;
        let px = dp(slot.dpi, panel.style.font_size);
        // Keep a caret visible at a partially scrolled column edge.
        cell.left = cell.left.min((cell.right - 2 * px).max(viewport.left));
        let family = desktop
            .label_font()
            .family
            .as_deref()
            .unwrap_or(panel.design.definition().typography.family);
        Ok(Some((cell, typography::make_font(family, px, false)?)))
    }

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
        let source = if matches!(self.backdrop, super::Base::Preview { .. }) {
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
            // Composite lifted art on top of the completed surface, not in
            // its rounded foreground texture. A dirty strip can miss the
            // surface entirely and still cut through the enlarged icon.
            if !panel.lifted.is_empty() {
                let mut out = Paint::new(self.bounds, clip, self.dib.pixels());
                let content = Content {
                    panel: f,
                    colors: panel.colors,
                    scene,
                    images,
                };
                if panel.colors.high.is_none() && f.design.panel_motion().magnetic {
                    frost::lens(&mut out, f, panel.colors);
                }
                let start = panel.items.end - f.slots.len();
                for &i in &panel.lifted {
                    content.art(
                        &mut out,
                        &f.slots[i],
                        &scene.frames[start + i],
                        start + i - panel.items.start,
                    );
                }
            }
            if let Some(t) = f.paint.transfer.filter(|_| scene.contrast.is_none()) {
                let mut out = Paint::new(self.bounds, clip, self.dib.pixels());
                liquid::transfer(&mut out, &mut self.containers.text, f, t)?;
            }
        }
        self.containers.scratch = scratch;
        let mut out = Paint::new(self.bounds, clip, self.dib.pixels());
        if let Some(tip) = &scene.panels.tooltip {
            tip.draw(&mut out);
        }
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
        if let Some(nav) = &panel.navigation {
            nav.paint(layer, &mut self.text, f, colors)?;
        }
        let table = f.details();
        if let Some(table) = &table {
            details::chrome(layer, &mut self.text, f, colors, table)?;
        }
        if let Some(view) = f.viewport() {
            if panel.lifted.is_empty() && colors.high.is_none() && f.design.panel_motion().magnetic
            {
                frost::lens(layer, f, colors);
            }
            if f.paint.empty != 0
                && let Some(mut viewport) = layer.clipped(view)
            {
                chrome::empty(
                    &mut viewport,
                    &mut self.text,
                    f,
                    colors,
                    f.paint.empty.into(),
                )?;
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
                if slot.alpha == 0 || colors.high.is_some() && !slot.interactive() {
                    continue;
                }
                let live = index + f.slots.len() >= panel.items.len();
                // A fully visible icon can borrow the adjacent panel padding
                // for its rounded halo. A partial cell, including its halo,
                // is cropped on the original sampling grid.
                if (!live || !f.lifted(slot))
                    && (intersection(colors.focus_ring(f, slot), layer.clip()).is_some()
                        || intersection(slot.icon, layer.clip()).is_some())
                {
                    if live
                        && !f.style.layout.list()
                        && view.intersection(slot.icon) == Some(slot.icon)
                        && f.paint.turn_left.is_none()
                    {
                        content_layer.art(layer, slot, frame, index);
                    } else if let Some(mut viewport) = layer.clipped(view) {
                        content_layer.art(&mut viewport, slot, frame, index);
                    }
                }
                if let Some(r) = slot.label
                    && intersection(r, layer.clip()).is_some()
                    && let Some(mut viewport) = layer.clipped(view)
                {
                    content_layer.name(&mut viewport, &mut self.text, slot, frame, r)?;
                }
                if let Some(table) = &table
                    && let Some(mut viewport) = layer.clipped(Rect {
                        left: table.split(),
                        ..view
                    })
                    && slot.bounds.overlaps(viewport.clip())
                {
                    content_layer.metadata(
                        &mut viewport,
                        self,
                        slot,
                        frame,
                        table,
                        &panel.rows[index],
                    )?;
                }
            }
        }
        if let Some(r) = panel.navigation.as_ref().and_then(|n| n.band) {
            round(layer, r, dp(f.dpi, 2), fade(colors.accent, 110));
            round(layer, inset(r, 1), dp(f.dpi, 2), fade(colors.accent, 35));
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
    fn art(&self, out: &mut Paint<'_>, slot: &Slot, f: &Frame, index: usize) {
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
                return;
            }
            255
        } else {
            u32::from(slot.alpha)
        };
        let focus = f.focused && scene.focused;
        let icon = slot.icon;
        let style = scene.icon_style(slot.id, Some(panel.id));
        let system = style == super::IconStyle::default()
            || super::icon_style::Sample {
                icon,
                dpi: slot.dpi,
                accent: scene.accent,
                hot: f.hot,
                selected: f.selected,
                alpha,
            }
            .draw(out, style);
        let mark = (system && (f.selected || f.hot)) || (focus && !f.selected);
        if colors.glass.is_some() && (mark || scene.panels.pressed == Some(slot.id)) {
            let pressed = scene.panels.pressed == Some(slot.id);
            frost::mark(out, panel, colors, slot, f.selected, focus, pressed);
        } else if mark {
            let r = colors.focus_ring(panel, slot);
            let radius = if panel.style.layout.list() {
                design::radius(panel)
            } else {
                w(r) / 4
            };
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
        let image = super::icon_style::crop(
            images.peek(slot.id, slot.image_size),
            scene.shape(slot.id, Some(panel.id)),
            scene.crop(slot.id, Some(panel.id)),
            slot.dpi,
            w(slot.icon),
        );
        let opacity = if scene.is_cut(slot.id) || (scene.panels.dragging && f.selected) {
            107
        } else {
            255
        };
        if colors.high.is_none()
            && panel.design.panel_motion().rolling
            && let Some(face) = frost::turn(panel, index)
        {
            face.draw(out, &image, opacity);
        } else {
            out.smooth_icon(image.view(), icon, alpha * opacity / 255);
        }
    }

    fn name(
        &self,
        out: &mut Paint<'_>,
        text: &mut typography::Cache,
        slot: &Slot,
        f: &Frame,
        r: Rect,
    ) -> AppResult<()> {
        let Self {
            panel,
            colors,
            scene,
            ..
        } = *self;
        if let Some(name) = f.lines.first() {
            let alpha = if colors.high.is_some() {
                255
            } else {
                u32::from(slot.alpha)
            };
            let list = panel.style.layout.list();
            let ink = match scene.contrast {
                Some(c) if list && f.selected => Some(c.active_text),
                _ => colors.text(colors.ink),
            };
            let ty = name_type(panel, slot, ink);
            // Keep captions on their baselines and never superimpose two names.
            let alpha = if panel.paint.closed != 0 || !panel.paint.slots.is_empty() {
                (alpha * 2).saturating_sub(255)
            } else {
                alpha
            };
            if alpha == 0 {
                return Ok(());
            }
            text.draw(out, r, name, Type { alpha, ..ty })?;
        }
        Ok(())
    }
}

fn name_type(panel: &PanelFrame, slot: &Slot, ink: Option<u32>) -> Type {
    Type {
        center: if panel.style.layout.list() { 0 } else { 255 },
        tail: true,
        ..Type::new(dp(slot.dpi, panel.style.font_size), ink)
    }
}
