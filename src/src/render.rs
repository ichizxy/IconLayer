//! One renderer for the normal preview, DWM layer, and reference capture.
mod backdrop;
mod backend;
mod containers;
pub(crate) use containers::directory::{Button, DirectoryView, FileCell, Link, Navigation};
pub(crate) mod icon_style;
#[cfg(test)]
mod label_tests;
mod labels;
mod live;
#[cfg(test)]
mod motion;
pub(crate) mod selection;
use desktop_settings::icons::{Check, Scope as IconScope, Style as IconStyle, Styles};
mod upload;

pub(crate) use labels::LabelStyle;
pub(crate) use ui_core::material::Texture as Wallpaper;

use crate::{
    AppResult,
    model::{Desktop, Frame, Layer, Rect},
    pixels::{Dib, Image, fade, over},
    shell::Images,
    text,
};
use backdrop::Base;
#[cfg(test)]
pub(crate) use backend::GPU_PATCHES;
use backend::SurfaceDriver;
use std::{borrow::Cow, collections::HashMap, sync::Arc};
use ui_core::budget::DESKTOP;
use ui_core::damage::{Band, Damage, Sparse};
use ui_core::material::Backend;
use ui_core::raster::{Paint, mix};
use windows::Win32::{
    Graphics::Gdi::*,
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Contrast {
    pub window: u32,
    pub text: u32,
    pub highlight: u32,
    pub active_text: u32,
}

impl Contrast {
    pub fn detect() -> Option<Self> {
        let mut value = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let high = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                value.cbSize,
                Some((&raw mut value).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_err()
            || value.dwFlags.contains(HCF_HIGHCONTRASTON);
        high.then(|| Self {
            window: system_color(COLOR_WINDOW),
            text: system_color(COLOR_WINDOWTEXT),
            highlight: system_color(COLOR_HIGHLIGHT),
            active_text: system_color(COLOR_HIGHLIGHTTEXT),
        })
    }
}

fn system_color(id: SYS_COLOR_INDEX) -> u32 {
    0xff000000 | (unsafe { GetSysColor(id) }.swap_bytes() >> 8)
}

// Borrow the frame's strings on a cache hit. Only admitted masks and
// measurements need their own copy, independent of the scene lifetime.
#[derive(Hash, Eq, PartialEq)]
struct TextKey<'a, T: ?Sized + ToOwned, S> {
    text: Cow<'a, T>,
    style: S,
}

impl<'a, T: ?Sized + ToOwned + 'static, S> TextKey<'a, T, S> {
    fn new(text: &'a T, style: S) -> Self {
        Self {
            text: Cow::Borrowed(text),
            style,
        }
    }

    fn into_owned(self) -> TextKey<'static, T, S> {
        TextKey {
            text: Cow::Owned(self.text.into_owned()),
            style: self.style,
        }
    }
}

type Label = TextKey<
    'static,
    [String],
    (
        bool,
        u32,
        i32,
        i32,
        bool,
        Option<u32>,
        Option<labels::Plate>,
    ),
>;

/// All cached images share one font choice. Switching families invalidates
/// the entire bank even when glyph runs, point size and line height match.
#[derive(Default)]
struct Labels {
    spec: text::LabelFont,
    fonts: HashMap<(u32, bool), text::Font>,
    masks: HashMap<Label, Image>,
    bytes: usize,
}

impl Labels {
    fn select(&mut self, spec: &text::LabelFont) {
        if self.spec != *spec {
            *self = Self {
                spec: spec.clone(),
                ..Self::default()
            };
        }
    }

    fn font(&mut self, dpi: u32, native: bool) -> AppResult<&text::Font> {
        use std::collections::hash_map::Entry;
        Ok(match self.fonts.entry((dpi, native)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(text::Font::for_label(&self.spec, dpi, native)?),
        })
    }
}

#[derive(Clone, Copy)]
pub enum Background {
    Preview,
    Transparent,
    Solid(u32),
}

fn wallpaper(w: i32, h: i32) -> Vec<u32> {
    let mut result = vec![0; (w * h) as usize];
    let blend = |from, to, t: f32| {
        let k = (t.clamp(0., 1.) * 255.) as u32;
        fade(from, 255 - k) + fade(to, k)
    };
    for x in 0..w {
        let u = x as f32 / w as f32;
        let mut hills = [0.; 5];
        for (layer, hill) in hills.iter_mut().enumerate() {
            let k = layer as f32;
            let p = u * 5. + k * 2.3;
            *hill = 0.53
                + 0.096 * k
                + 0.07 * p.sin()
                + 0.035 * (p * 2.5).sin()
                + 0.014 * (p * 6.2).cos()
                + 0.004 * (p * 16.).cos()
                + 0.0015 * (p * 63.).cos();
        }
        for y in 0..h {
            let v = y as f32 / h as f32;
            let r = ((u - 0.76) * 1.2).powi(2) + (v - 0.52).powi(2);
            let mut color = blend(0xff0e304f, 0xff3ba9c5, v + u * 0.2);
            color = blend(color, 0xfffceac8, 0.95 / (1. + 20. * r));
            for (layer, &ridge) in hills.iter().enumerate() {
                let dy = v - ridge;
                if dy >= 0. {
                    let ground =
                        [0xff327da5, 0xff225983, 0xff153f65, 0xff0d2c4a, 0xff091f37][layer];
                    let haze = (0.18 / (1. + 16. * r) + dy * 1.75) * (1. - layer as f32 * 0.17);
                    let rock = blend(ground, 0xff9bd4e3, haze);
                    color = blend(color, rock, dy * h as f32);
                }
            }
            result[(y * w + x) as usize] = blend(color, 0xff082548, 0.47 * (1. - u).powi(2));
        }
    }
    result
}

/// File IDs belong to a shared listing. Only the initiating view should
/// hide its name while the native rename window is visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Editing {
    Desktop(usize),
    Directory(crate::shelf::TabId, usize),
}

pub struct Canvas {
    pub bounds: Rect,
    pub dib: Dib,
    pub(crate) cut: Vec<usize>,
    pub(crate) editing: Option<Editing>,
    pub(crate) directories: HashMap<u64, DirectoryView>,
    backdrop: Base,
    wallpaper: Option<Arc<Wallpaper>>,
    desktop_theme: Option<HashMap<u32, selection::Theme>>,
    labels: Labels,
    containers: containers::Cache,
    surfaces: SurfaceDriver,
    previous: Option<Scene>,
    pub(crate) grid_motion: Option<crate::animation::grid::Motion>,
    pending: Option<Rect>,
    sparse: Option<Sparse>,
    raster: u64,
    pub(crate) contrast: Option<Contrast>,
    pub(crate) icons: Arc<Styles>,
    pub(crate) label_style: LabelStyle,
}

// A print or capture may advance the raster without updating the HWND.
// Keep its damage until the matching submission succeeds.
#[derive(Clone, Copy)]
pub(crate) struct LayerFrame {
    pub dc: HDC,
    pub bounds: Rect,
    pub dirty: Option<Rect>,
    sparse: Option<Sparse>,
    raster: u64,
}

// Compare the inputs to the actual raster, not just the model revision:
// asynchronous images, an expanded label, focus and even a vanished ghost
// can all change pixels without changing the stored arrangement.
struct Scene {
    wallpaper: Option<Arc<Wallpaper>>,
    frames: Vec<Frame>,
    panels: containers::Projection,
    native: bool,
    font: text::LabelFont,
    caption: Option<Caption>,
    textures: Vec<u64>,
    band: Option<Band>,
    cut: Vec<usize>,
    contrast: Option<Contrast>,
    icons: Arc<Styles>,
    item_styles: HashMap<usize, IconScope>,
    accent: u32,
    label_style: LabelStyle,
    focused: bool,
}

#[derive(PartialEq, Eq)]
enum Pass {
    Cell,
    Image,
    Whole,
}

/// A compressed cell keeps its normal hit rectangle. Only its text expands,
/// horizontally between icon centres, above the row at the bottom edge.
#[derive(PartialEq, Eq)]
pub(crate) struct Caption {
    pub id: usize,
    pub rect: Rect,
    pub dpi: u32,
    pub text: String,
}

impl Caption {
    fn replaces(&self, frame: &Frame) -> bool {
        self.id == frame.id || intersection(self.rect, frame.label).is_some()
    }

    fn measure(
        desktop: &Desktop,
        frames: &[Frame],
        focused: bool,
        labels: &mut Labels,
    ) -> AppResult<Option<Self>> {
        let Some(id) = desktop.caption(focused) else {
            return Ok(None);
        };
        let screen = desktop.screen(id);
        let work = screen.work;
        let Some(icon) = frames.iter().find(|f| f.id == id).map(|f| f.icon) else {
            return Ok(None);
        };
        let name = screen.labels[id].concat();
        let mut dpi = screen.physical_dpi;
        loop {
            let limit = (work.right - work.left).min(4 * dpi as i32);
            let padding = (limit / 6).min(12);
            let (text, size) = text::caption(labels.font(dpi, false)?, &name, limit - padding)?;
            let w = (size.cx + padding).min(limit);
            let h = size.cy + 4;
            let left =
                (icon.left + (icon.right - icon.left - w) / 2).clamp(work.left, work.right - w);
            // Free placement can stagger neighbouring columns. Consider the
            // actual centres in this span, not a presumed uniform row pitch.
            let mut rows = vec![work.top - 1, work.bottom];
            for f in frames {
                let r = f.icon;
                let x = r.left + (r.right - r.left) / 2;
                let y = r.top + (r.bottom - r.top) / 2;
                if (left..left + w).contains(&x) && (work.top..work.bottom).contains(&y) {
                    rows.push(y);
                }
            }
            rows.sort_unstable();
            rows.dedup();
            let (_, _, top, space) = rows
                .windows(2)
                .map(|pair| {
                    let lo = pair[0] + 1;
                    let hi = pair[1];
                    let space = hi - lo;
                    let below = lo >= icon.top + (icon.bottom - icon.top) / 2;
                    let ideal = if below {
                        icon.bottom + 1
                    } else {
                        icon.top - h - 1
                    };
                    // Divide scarce clearance between the two rows instead
                    // of covering half of one neighbour's icon.
                    let gap = ((space - h) / 2).clamp(0, h / 6);
                    let top = ideal.clamp(lo + gap, (hi - h - gap).max(lo + gap));
                    let distance = (top - ideal).abs() + i32::from(!below);
                    ((h - space).max(0), distance, top, space)
                })
                .filter(|&(_, distance, _, _)| distance <= h + (icon.bottom - icon.top))
                .min()
                .unwrap_or((h, 0, 0, 0));
            if space >= h {
                return Ok(Some(Self {
                    id,
                    dpi,
                    text,
                    rect: Rect {
                        left,
                        top,
                        right: left + w,
                        bottom: top + h,
                    },
                }));
            }
            // A very tight row on an unusually high-DPI panel can be
            // shorter than the physical font. Remeasure a smaller font
            // rather than clipping glyphs or covering an icon centre.
            let minimum = if labels.spec == text::LabelFont::default() {
                96
            } else {
                36
            };
            if dpi <= minimum || space <= 4 {
                return Ok(None);
            }
            dpi = ((dpi * (space - 4) as u32) / size.cy as u32).max(minimum);
        }
    }
}

fn extent(f: &Frame) -> Rect {
    if f.lines.is_empty() {
        return f.bounds;
    }
    Rect {
        left: f.bounds.left.min(f.label.left - 2),
        right: f.bounds.right.max(f.label.right + 2),
        top: f.bounds.top.min(f.label.top),
        bottom: f.bounds.bottom.max(f.label.bottom + 4),
    }
}

fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    a.intersection(b)
}

fn enclosing(a: Rect, b: Rect) -> Rect {
    a.enclosing(b)
}

impl Scene {
    fn new(desktop: &Desktop, focused: bool, canvas: &mut Canvas) -> AppResult<Self> {
        canvas.labels.select(desktop.label_font());
        let mut frames = desktop.frames();
        // The native EDIT replaces the label. Do not leave the old text,
        // plate or expanded selection behind it when the name shrinks.
        if let Some(Editing::Desktop(id)) = canvas.editing
            && let Some(frame) = frames.iter_mut().find(|f| f.id == id && !f.ghost)
        {
            frame.lines.clear();
            frame.selected = false;
            frame.focused = false;
            frame.hot = false;
            frame.checkbox = None;
            frame.layer = Layer::Front;
        }
        let panels = containers::Projection::capture(desktop, &mut frames, canvas)?;
        if let Some(motion) = &canvas.grid_motion {
            motion.apply(&mut frames[..panels.start]);
        }
        // Keep the lookup order local to the scene, independent of the
        // clipboard source. Window IDs normally arrive sorted already.
        let mut cut = canvas.cut.clone();
        cut.sort_unstable();
        Ok(Self {
            wallpaper: canvas.wallpaper.clone().filter(|_| {
                canvas.contrast.is_none() && panels.glass(canvas.bounds).next().is_some()
            }),
            caption: if canvas.editing.is_some() {
                None
            } else {
                Caption::measure(
                    desktop,
                    &frames[..panels.start],
                    focused,
                    &mut canvas.labels,
                )?
            },
            panels,
            native: desktop.native_pixels(),
            font: desktop.label_font().clone(),
            frames,
            textures: Vec::new(),
            band: desktop.marquee().map(|rect| {
                let (fill, edge) = if canvas.desktop_theme.is_some() && canvas.contrast.is_none() {
                    (
                        fade(system_color(COLOR_HOTLIGHT), 70),
                        system_color(COLOR_HIGHLIGHT),
                    )
                } else {
                    (
                        fade(0xff0078d7, 62),
                        canvas.contrast.map_or(0xff0078d7, |c| c.highlight),
                    )
                };
                Band { rect, fill, edge }
            }),
            cut,
            contrast: canvas.contrast,
            icons: canvas.icons.clone(),
            item_styles: if canvas
                .icons
                .overrides
                .keys()
                .chain(canvas.icons.shapes.keys())
                .chain(canvas.icons.crops.keys())
                .any(|k| matches!(k, IconScope::Item(_)))
            {
                desktop
                    .layout_items()
                    .iter()
                    .enumerate()
                    .filter_map(|(id, _)| {
                        let key = icon_style::item_scope(desktop, id)?;
                        (canvas.icons.overrides.contains_key(&key)
                            || canvas.icons.shapes.contains_key(&key)
                            || canvas.icons.crops.contains_key(&key))
                        .then_some((id, key))
                    })
                    .collect()
            } else {
                HashMap::new()
            },
            accent: if canvas.icons.global == IconStyle::default()
                && canvas.icons.overrides.is_empty()
            {
                0
            } else {
                crate::settings::theme::Palette::styled(
                    desktop.board.design(),
                    crate::settings::theme::system_dark(),
                    false,
                )
                .accent
            },
            label_style: if canvas.contrast.is_some() {
                LabelStyle::Native
            } else {
                canvas.label_style
            },
            focused,
        })
    }

    fn icon_style(&self, id: usize, panel: Option<u64>) -> IconStyle {
        if self.contrast.is_some() {
            return IconStyle::default();
        }
        self.item_styles
            .get(&id)
            .and_then(|key| self.icons.overrides.get(key))
            .copied()
            .or_else(|| {
                panel.and_then(|id| self.icons.overrides.get(&IconScope::Panel(id)).copied())
            })
            .unwrap_or(self.icons.global)
    }

    fn crop(&self, id: usize, panel: Option<u64>) -> desktop_settings::icons::Crop {
        let parent = panel.map_or(IconScope::Global, IconScope::Panel);
        self.icons
            .crop(self.item_styles.get(&id).copied().unwrap_or(parent), parent)
    }
    fn shape(&self, id: usize, panel: Option<u64>) -> desktop_settings::icons::Shape {
        let parent = panel.map_or(IconScope::Global, IconScope::Panel);
        self.icons
            .shape(self.item_styles.get(&id).copied().unwrap_or(parent), parent)
    }

    fn is_cut(&self, id: usize) -> bool {
        self.cut.binary_search(&id).is_ok()
    }

    #[cfg(test)]
    fn damage(&self, old: &Self, area: Rect) -> Vec<Rect> {
        self.frame_damage(old, area).finish(None).0
    }

    fn frame_damage(&self, old: &Self, area: Rect) -> Damage {
        let mut dirty = Damage::new(area);
        if self.native != old.native
            || self.font != old.font
            || self.contrast != old.contrast
            || self.icons != old.icons
            || self.item_styles != old.item_styles
            || self.accent != old.accent
            || self.label_style != old.label_style
            || self.cut != old.cut
        {
            dirty.include(area);
            return dirty;
        }
        let mut include = |r| dirty.include(r);
        if self.caption != old.caption {
            for scene in [old, self] {
                if let Some(c) = &scene.caption {
                    include(c.rect);
                    for f in scene.frames[..scene.panels.start]
                        .iter()
                        .filter(|f| c.replaces(f))
                    {
                        include(extent(f));
                    }
                }
            }
        }
        for i in 0..self.panels.start.max(old.panels.start) {
            let a = old.frames[..old.panels.start].get(i);
            let b = self.frames[..self.panels.start].get(i);
            if a != b
                || old.textures[..old.panels.start].get(i)
                    != self.textures[..self.panels.start].get(i)
                || self.focused != old.focused && a.is_some_and(|f| f.focused)
            {
                if let Some(f) = a {
                    include(extent(f));
                }
                if let Some(f) = b {
                    include(extent(f));
                }
            }
        }
        containers::damage(old, self, &mut include);
        dirty.band(old.band, self.band);
        self.wallpaper_damage(old, area, &mut dirty);
        dirty
    }
}

impl Canvas {
    pub(crate) fn refresh_labels(&mut self) {
        self.labels = Labels::default();
        self.containers = containers::Cache::default();
        if let Some(themes) = &mut self.desktop_theme {
            themes.clear();
        }
        self.previous = None;
    }

    pub(crate) fn caption(&self) -> Option<&Caption> {
        self.previous.as_ref()?.caption.as_ref()
    }

    // Validation only: recompute these patches from today's model and
    // textures on fresh transparent buffers. Never poll or enqueue images,
    // touch retained damage state, or issue a second window submission.
    pub(crate) fn check_patches(
        &mut self,
        desktop: &Desktop,
        images: &Images,
        focused: bool,
        patches: &[Rect],
    ) -> AppResult<usize> {
        let scene = Scene::new(desktop, focused, self)?;
        let mut checked = 0;
        for &patch in patches {
            let clip = intersection(patch, self.bounds).ok_or("验证区域不在图层上")?;
            let mut expected = Canvas::new(clip, Background::Transparent)?;
            expected.contrast = self.contrast;
            expected.cut.clone_from(&self.cut);
            expected.paint(&scene, images, clip)?;
            let w = (clip.right - clip.left) as usize;
            let stride = self.dib.w as usize;
            let origin = (clip.top - self.bounds.top) as usize * stride
                + (clip.left - self.bounds.left) as usize;
            let pixels = self.dib.pixels();
            for (y, row) in expected.dib.pixels().chunks_exact(w).enumerate() {
                let at = origin + y * stride;
                if pixels[at..at + w] != *row {
                    return Err(format!(
                        "提交像素与模型不一致 x={} y={}",
                        clip.left,
                        clip.top + y as i32
                    ));
                }
                checked += w;
            }
        }
        Ok(checked)
    }

    pub fn new(bounds: Rect, background: Background) -> AppResult<Self> {
        let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
        let dib = Dib::new(w, h)?;
        let backdrop = match background {
            Background::Preview => Base::Preview {
                pixels: wallpaper(w, h),
                state: Box::default(),
            },
            // Non-zero alpha makes empty pixels take mouse input without
            // replacing Explorer's wallpaper.
            Background::Transparent => Base::Solid(0x01000000),
            Background::Solid(color) => Base::Solid(color),
        };
        Ok(Self {
            dib,
            bounds,
            backdrop,
            wallpaper: None,
            desktop_theme: matches!(background, Background::Transparent).then(HashMap::new),
            cut: Vec::new(),
            editing: None,
            directories: HashMap::new(),
            labels: Labels::default(),
            containers: containers::Cache::default(),
            surfaces: SurfaceDriver::desktop(),
            previous: None,
            grid_motion: None,
            pending: None,
            sparse: None,
            raster: 0,
            contrast: None,
            icons: Default::default(),
            label_style: LabelStyle::Native,
        })
    }

    /// Install a compositor for this canvas, or restore direct CPU rendering.
    /// An unchanged scene must still be redrawn with the new compositor.
    pub(crate) fn set_surface_backend(&mut self, backend: Option<Box<dyn Backend>>) {
        self.surfaces = SurfaceDriver::new(backend);
        self.previous = None;
        if let Base::Preview { state, .. } = &mut self.backdrop {
            state.discard_exposures();
        }
    }

    /// Crossfade two owned skies, 0 = dusk, 255 = dawn. The host drives
    /// progress; no wallpaper polling, timers or reads from the window.
    pub(crate) fn set_preview_light(&mut self, daylight: u8) {
        if self.contrast.is_none()
            && let Base::Preview { pixels, state } = &mut self.backdrop
            && state.set_light(pixels, self.dib.w, self.dib.h, daylight)
        {
            self.previous = None;
        }
    }

    pub(crate) fn transition_grid(&mut self, desktop: &Desktop, enabled: bool) {
        self.grid_motion = self
            .previous
            .as_ref()
            .filter(|_| enabled)
            .and_then(|scene| {
                crate::animation::grid::Motion::between(
                    &scene.frames[..scene.panels.start],
                    desktop,
                    std::time::Instant::now(),
                )
            });
    }

    pub fn draw(&mut self, desktop: &Desktop, images: &mut Images, focused: bool) -> AppResult<()> {
        self.draw_frame(desktop, images, focused, None)
    }

    fn draw_frame(
        &mut self,
        desktop: &Desktop,
        images: &mut Images,
        focused: bool,
        daylight: Option<u8>,
    ) -> AppResult<()> {
        self.select_preview(desktop.board.design().definition().background.preview);
        let mut scene = Scene::new(desktop, focused, self)?;
        images.prepare(&scene.frames);
        scene.textures = scene
            .frames
            .iter()
            .map(|f| images.serial(f.id, f.image_size))
            .collect();
        let mut sparse = None;
        let mut damage = self.previous.take().map(|old| {
            let (patches, split) = scene.frame_damage(&old, self.bounds).finish(self.pending);
            sparse = split;
            patches
        });
        self.relight(&scene, images, daylight, &mut damage)?;
        if let Some(patches) = &damage {
            // Each patch restores the backdrop first, so overlaps never
            // double-blend translucent selection or ghost pixels.
            for &clip in patches {
                self.paint(&scene, images, clip)?;
            }
            if sparse.is_some() {
                self.sparse = sparse;
            }
        } else {
            self.paint(&scene, images, self.bounds)?;
        }
        if self.surfaces.needs_replay() {
            // Earlier patches (even from previous frames) may still contain
            // backend pixels. Restore from the backdrop once, including all
            // overlapping layers, without taking a full-frame backup.
            self.set_surface_backend(None);
            self.paint(&scene, images, self.bounds)?;
            // A loss while building a preview exposure invalidates both
            // endpoints. Rebuild the same transition on the CPU.
            self.relight(&scene, images, daylight, &mut damage)?;
        }
        if scene.wallpaper.is_none() {
            self.wallpaper = None;
        }
        self.previous = Some(scene);
        Ok(())
    }

    pub(crate) fn layer_frame(&self) -> LayerFrame {
        LayerFrame {
            dc: self.dib.dc,
            bounds: self.bounds,
            dirty: self.pending,
            sparse: self.sparse,
            raster: self.raster,
        }
    }

    pub(crate) fn matches(&self, frame: LayerFrame) -> bool {
        self.dib.dc == frame.dc && self.raster == frame.raster && self.bounds == frame.bounds
    }

    pub(crate) fn submitted(&mut self, frame: LayerFrame) -> bool {
        // Windows can synchronously re-enter paint or replace the entire
        // canvas. Never acknowledge a newer raster with an older receipt.
        if !self.matches(frame) {
            self.invalidate_upload();
            return false;
        }
        self.pending = None;
        self.sparse = None;
        true
    }

    pub(crate) fn invalidate_upload(&mut self) {
        self.mark_dirty(self.bounds);
    }

    fn mark_dirty(&mut self, clip: Rect) {
        self.raster = upload::next_raster();
        // A second raster before submission (e.g. WM_PRINTCLIENT) must
        // include *all* previous damage, not just its latest glass panes.
        self.sparse = None;
        self.pending = Some(self.pending.map_or(clip, |r| enclosing(r, clip)));
    }

    fn paint(&mut self, scene: &Scene, images: &Images, clip: Rect) -> AppResult<()> {
        self.mark_dirty(clip);
        self.labels.select(&scene.font);
        self.backdrop
            .restore(&mut Paint::new(self.bounds, clip, self.dib.pixels()), clip);
        let frames = &scene.frames[..scene.panels.start];
        let split = if scene.panels.is_empty() {
            frames.len()
        } else {
            frames.partition_point(|f| !f.ghost)
        };
        self.paint_items(scene, images, clip, &frames[..split])?;
        let mut out = Paint::new(self.bounds, clip, self.dib.pixels());
        if let Some(c) = &scene.caption
            && intersection(c.rect, clip).is_some()
        {
            let (background, ink) = self.contrast.map_or((0xff142536, 0xffffffff), |palette| {
                (palette.window, palette.text)
            });
            let r = c.rect;
            let plate = labels::Plate::for_style(scene.label_style, c.dpi, 0);
            let label = text::raster_width(
                self.labels.font(c.dpi, false)?,
                r.bottom - r.top - 4,
                std::slice::from_ref(&c.text),
                false,
                Some(plate.map_or(ink, |p| p.ink)),
                r.right - r.left,
            )?;
            let label = if let Some(p) = plate {
                p.mount(label, c.dpi, r.bottom - r.top)
            } else {
                out.fill(r, background);
                label
            };
            out.image(label.view(), r.left, r.top, label.w, label.h, 255);
        }
        self.paint_panels(scene, images, clip)?;
        if split < frames.len() {
            self.paint_items(scene, images, clip, &frames[split..])?;
        }
        if let Some(band) = scene.band {
            let mut out = Paint::new(self.bounds, clip, self.dib.pixels());
            out.fill(band.rect, band.fill);
            out.edge(band.rect, band.edge);
        }
        Ok(())
    }

    fn paint_items(
        &mut self,
        scene: &Scene,
        images: &Images,
        clip: Rect,
        frames: &[Frame],
    ) -> AppResult<()> {
        let mut canvas = Paint::new(self.bounds, clip, self.dib.pixels());
        // Native images can be closer than one cell. Keep every compact
        // title below every image, then draw an unfolded panel and ghosts
        // above both. Generated layouts need just the single whole pass.
        let split = if scene.native {
            frames.partition_point(|f| !f.ghost && f.layer != Layer::Unfolded)
        } else {
            0
        };
        let (cells, top) = frames.split_at(split);
        for (f, pass) in cells
            .iter()
            .map(|f| (f, Pass::Cell))
            .chain(cells.iter().map(|f| (f, Pass::Image)))
            .chain(top.iter().map(|f| (f, Pass::Whole)))
        {
            let r = f.bounds;
            let area = if pass == Pass::Image {
                f.icon
            } else {
                extent(f)
            };
            let Some(mut out) = canvas.clipped(area) else {
                continue;
            };
            if pass == Pass::Image || f.layer == Layer::Unfolded && !f.ghost {
                // Rebuild this region over the original background, even
                // through the transparent corners of an imported image.
                self.backdrop.restore(&mut out, r);
            }
            let ink = self
                .contrast
                .map(|c| if f.selected { c.active_text } else { c.text });
            let theme = if !f.ghost && ink.is_none() && (f.hot || f.selected) {
                self.desktop_theme.as_mut().map(|themes| {
                    themes
                        .entry(f.dpi)
                        .or_insert_with(|| selection::Theme::new(f.dpi))
                })
            } else {
                None
            };
            let style = scene.icon_style(f.id, None);
            let system = f.ghost
                || style == IconStyle::default()
                || icon_style::Sample {
                    icon: f.icon,
                    dpi: f.dpi,
                    accent: scene.accent,
                    hot: f.hot,
                    selected: f.selected,
                    alpha: 255,
                }
                .draw(&mut out, style);
            if let Some(c) = self.contrast
                && !f.ghost
            {
                out.fill(r, if f.selected { c.highlight } else { c.window });
                if f.hot {
                    out.edge(r, if f.selected { c.active_text } else { c.text });
                }
            } else if system && let Some(theme) = &theme {
                theme.highlight(&mut out, f);
            } else if system && !f.ghost && (f.selected || f.hot) {
                let strength = match (f.selected, f.hot) {
                    (true, true) => 77,
                    (true, false) => 51,
                    _ => 27,
                };
                out.fill(r, fade(0xff0087ff, strength));
                if f.hot {
                    out.edge(r, fade(0xffbcddfc, strength + 45));
                }
            }
            let alpha = if f.ghost { 148 } else { 255 };
            if pass != Pass::Cell {
                let image = icon_style::crop(
                    images.peek(f.id, f.image_size),
                    scene.shape(f.id, None),
                    scene.crop(f.id, None),
                    f.dpi,
                    f.icon.right - f.icon.left,
                );
                out.icon(
                    image.view(),
                    f.icon,
                    if scene.is_cut(f.id) { 107 } else { alpha },
                );
            }
            if pass != Pass::Image
                && !f.lines.is_empty()
                && scene.caption.as_ref().is_none_or(|c| !c.replaces(f))
            {
                let width = f.label.right - f.label.left + 4;
                let plate =
                    labels::Plate::for_style(scene.label_style, f.dpi, f.label.left - r.left);
                let key = TextKey::new(
                    f.lines.as_slice(),
                    (scene.native, f.dpi, f.line_px, width, f.clipped, ink, plate),
                );
                let temporary;
                let label = if let Some(mask) = self.labels.masks.get(&key) {
                    mask
                } else {
                    let text_ink = ink.or_else(|| plate.map(|p| p.ink));
                    let font = self.labels.font(f.dpi, scene.native)?;
                    let mask = if scene.native {
                        text::raster_title(font, f.line_px, &f.lines, f.clipped, text_ink, width)?
                    } else {
                        text::raster_width(font, f.line_px, &f.lines, f.clipped, text_ink, width)?
                    };
                    let mask = if let Some(p) = plate {
                        p.mount(mask, f.dpi, f.line_px * f.lines.len() as i32)
                    } else {
                        mask
                    };
                    if let Some(slot) = DESKTOP.limits().labels.insert_mask(
                        self.labels.bytes,
                        self.labels.masks.len(),
                        mask.data.len(),
                    ) {
                        if slot.clear {
                            self.labels.masks.clear();
                        }
                        self.labels.bytes = slot.bytes;
                        self.labels.masks.entry(key.into_owned()).or_insert(mask)
                    } else {
                        temporary = mask;
                        &temporary
                    }
                };
                let height = f.label.bottom - f.label.top + 4;
                let width = ((label.w * height + label.h / 2) / label.h).max(1);
                out.image(
                    label.view(),
                    f.label.left - 2 - plate.map_or(0, |p| p.extra) + (label.w - width) / 2,
                    f.label.top,
                    width,
                    height,
                    alpha,
                );
            }
            if pass != Pass::Cell
                && let Some(box_rect) = f.checkbox
            {
                if style.check != Check::System {
                    icon_style::checkbox(
                        &mut out,
                        box_rect,
                        f.selected,
                        style.check,
                        style.color.unwrap_or(scene.accent),
                    );
                } else {
                    selection::check(
                        &mut out,
                        box_rect,
                        f.selected,
                        theme.and_then(|t| t.checkbox(f.selected)),
                    );
                }
            }
            if f.focused && scene.focused {
                if let Some(ink) = ink {
                    for n in 1..=2 {
                        out.edge(
                            Rect {
                                left: r.left + n,
                                top: r.top + n,
                                right: r.right - n,
                                bottom: r.bottom - n,
                            },
                            ink,
                        );
                    }
                } else {
                    out.focus(r);
                }
            }
        }
        Ok(())
    }
}

// Hand Shell exactly the bitmap footprint under the pointer. A thumbnail
// or the stock fallback need not have the dimensions of the displayed icon.
pub(crate) fn drag_bitmap(image: &Image, size: i32) -> Image {
    Image {
        w: size.max(0),
        h: size.max(0),
        data: image.view().icon_bitmap(size),
    }
}

#[test]
fn motion_pixels_before_and_after_grid_release() -> AppResult<()> {
    use crate::model::{Mods, Point, Screen};
    crate::check::menus::private(|| {
        let screen = |left, right, dpi| Screen {
            id: format!("screen-{dpi}"),
            work: Rect {
                left,
                top: 0,
                right,
                bottom: 520,
            },
            physical_dpi: dpi,
            dpi,
            line_px: (dpi / 6) as i32,
            checkboxes: false,
            labels: vec![vec!["one.txt".into()], vec!["two.txt".into()]],
        };
        let mut desktop = Desktop::new(vec![screen(0, 480, 144), screen(-640, 0, 96)])?;
        let mut canvas = Canvas::new(
            Rect {
                left: -640,
                top: 0,
                right: 480,
                bottom: 520,
            },
            Background::Transparent,
        )?;
        let mut images = Images::stock()?;
        let root = crate::fixture::fresh_dir("motion-raster")?;
        println!("Evidence: {}", crate::fixture::evidence(&root));
        let save = |canvas: &mut Canvas, name: &str| {
            let mut image = canvas.dib.image();
            for p in &mut image.data {
                *p = over(0xff132235, *p);
            }
            image.save(&root.join(name))
        };
        for n in [1, 2] {
            desktop.select_item(0);
            desktop.set_selected(1, n == 2);
            let original = [desktop.icon_frame(0).icon, desktop.icon_frame(1).icon];
            let before = desktop.revision();
            // Grab 12,6 physical pixels off centre at 144 DPI. Across the
            // seam the same grip must remain 8,4 pixels off centre at 96.
            desktop.down(
                Point {
                    x: 57 + 12,
                    y: 38 + 6,
                },
                Mods::default(),
            );
            let mut last = None;
            let mut grip = Point::default();
            for (x, y) in [(-339, 208), (-338, 208), (-338, 209), (-337, 210)] {
                grip = Point { x, y };
                desktop.move_to(grip);
                canvas.draw(&desktop, &mut images, true)?;
                let ghosts: Vec<_> = desktop.frames().into_iter().filter(|f| f.ghost).collect();
                assert_eq!(ghosts.len(), n);
                assert_eq!(desktop.revision(), before);
                let mut ink = Vec::new();
                for (id, f) in ghosts.iter().enumerate() {
                    assert_eq!(desktop.icon_frame(id).icon, original[id]);
                    let r = f.icon;
                    assert_eq!((r.left + 24, r.top + 24), (x - 8, y - 4 + 100 * id as i32));
                    let stride = canvas.dib.w;
                    let pixels = canvas.dib.pixels();
                    for row in r.top..r.bottom {
                        let i = (row * stride + r.left - canvas.bounds.left) as usize;
                        ink.extend_from_slice(&pixels[i..i + 48]);
                    }
                }
                assert!((146..=150).contains(&ink.iter().map(|p| p >> 24).max().unwrap()));
                if let Some(previous) = last.replace(ink) {
                    assert_eq!(previous, *last.as_ref().unwrap());
                }
                println!("n={n} cursor=({x},{y}) ghost={:?}", ghosts[0].icon);
            }
            save(&mut canvas, &format!("drag-{n}.png"))?;
            if n == 1 {
                desktop.cancel();
                assert_eq!(desktop.icon_frame(0).icon, original[0]);
            } else {
                desktop.up(grip);
                for id in 0..2 {
                    let landed = desktop.icon_frame(id).icon;
                    assert_eq!(
                        (landed.left + 24, landed.top + 24),
                        (-371, 225 + id as i32 * 100)
                    );
                }
                assert_ne!(before, desktop.revision());
            }
            canvas.draw(&desktop, &mut images, true)?;
            assert!(desktop.frames().iter().all(|f| !f.ghost));
            let left = desktop.screen(0).work;
            canvas.check_patches(
                &desktop,
                &images,
                true,
                &[Rect {
                    left: -640,
                    right: 0,
                    ..left
                }],
            )?;
        }
        save(&mut canvas, "snapped.png")
    })
}
