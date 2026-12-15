//! One renderer for the normal preview, DWM layer, and reference capture.
mod backdrop;
mod containers;
#[cfg(test)]
mod label_tests;
mod labels;
mod live;
#[cfg(test)]
mod motion;
mod selection;
mod upload;

pub(crate) use labels::LabelStyle;
pub(crate) use live::Wallpaper;

use crate::{
    AppResult,
    model::{Desktop, Frame, Layer, Rect},
    pixels::{Dib, Image, fade, over},
    shell::Images,
    text,
};
use std::{collections::HashMap, sync::Arc};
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

type Label = (
    bool,
    u32,
    i32,
    i32,
    Vec<String>,
    bool,
    Option<u32>,
    Option<labels::Plate>,
);
const LABEL_BYTES: usize = 32 << 20;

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

/// Blend pairs of channels without dropping a bit of coverage at the ends.
pub(in crate::render) fn mix(a: u32, b: u32, t: u32) -> u32 {
    let lerp = |x, y| {
        (((x & 0xff00ffu32) * (256 - t) + (y & 0xff00ffu32) * t + 0x800080u32) >> 8) & 0xff00ffu32
    };
    lerp(a, b) | lerp(a >> 8, b >> 8) << 8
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

pub struct Canvas {
    pub bounds: Rect,
    pub dib: Dib,
    pub(crate) cut: Vec<usize>,
    pub(crate) editing: Option<usize>,
    backdrop: Vec<u32>,
    preview: Option<backdrop::Preview>,
    wallpaper: Option<Arc<Wallpaper>>,
    desktop_theme: Option<HashMap<u32, selection::Theme>>,
    labels: Labels,
    containers: containers::Cache,
    previous: Option<Scene>,
    pending: Option<Rect>,
    sparse: Option<upload::Patches>,
    raster: u64,
    pub(crate) contrast: Option<Contrast>,
    pub(crate) label_style: LabelStyle,
}

// A print or capture may advance the raster without updating the HWND.
// Keep its damage until the matching submission succeeds.
#[derive(Clone, Copy)]
pub(crate) struct LayerFrame {
    pub dc: HDC,
    pub bounds: Rect,
    pub dirty: Option<Rect>,
    sparse: Option<upload::Patches>,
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
    label_style: LabelStyle,
    focused: bool,
}

#[derive(PartialEq, Eq)]
enum Pass {
    Cell,
    Image,
    Whole,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Band {
    rect: Rect,
    fill: u32,
    edge: u32,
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
        let icon = desktop.icon_frame(id).icon;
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
    Rect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

// Keep distant ghosts and perpendicular marquee strips separate. Coalesce
// neighbouring patches if doing so adds no pixels. Bound the number of scene
// traversals for bulk changes such as a reflow or a whole batch of thumbnails.
fn include_patch(patches: &mut Vec<Rect>, r: Rect) {
    let pixels = |r: Rect| i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
    if let Some(last) = patches.last_mut() {
        let both = enclosing(*last, r);
        if pixels(both) <= pixels(*last) + pixels(r) {
            *last = both;
            return;
        }
    }
    if patches.len() == 16 {
        let all = patches.drain(..).fold(r, enclosing);
        patches.push(all);
    } else {
        patches.push(r);
    }
}

fn band_damage(old: Option<Band>, new: Option<Band>, mut include: impl FnMut(Rect)) {
    if old == new {
        return;
    }
    // Zero-width/height marquees still paint their two edges.
    let padded = |r: Rect| Rect {
        left: r.left - 1,
        top: r.top - 1,
        right: r.right + 1,
        bottom: r.bottom + 1,
    };
    if let Some((a, b)) = old.zip(new)
        && a.fill == b.fill
        && a.edge == b.edge
        && intersection(a.rect, b.rect).is_some()
    {
        // The common interior already has exactly the desired blend. Include
        // both positions of each moving edge and everything it swept across.
        let (a, b) = (a.rect, b.rect);
        let span = enclosing(a, b);
        for (from, to) in [(a.left, b.left), (a.right, b.right)] {
            if from != to {
                include(Rect {
                    left: from.min(to) - 1,
                    right: from.max(to) + 1,
                    ..span
                });
            }
        }
        for (from, to) in [(a.top, b.top), (a.bottom, b.bottom)] {
            if from != to {
                include(Rect {
                    top: from.min(to) - 1,
                    bottom: from.max(to) + 1,
                    ..span
                });
            }
        }
    } else {
        for band in [old, new].into_iter().flatten() {
            include(padded(band.rect));
        }
    }
}

impl Scene {
    fn new(desktop: &Desktop, focused: bool, canvas: &mut Canvas) -> AppResult<Self> {
        canvas.labels.select(desktop.label_font());
        let mut frames = desktop.frames();
        // The native EDIT replaces the label. Do not leave the old text,
        // plate or expanded selection behind it when the name shrinks.
        if let Some(id) = canvas.editing
            && let Some(frame) = frames.iter_mut().find(|f| f.id == id && !f.ghost)
        {
            frame.lines.clear();
            frame.selected = false;
            frame.focused = false;
            frame.hot = false;
            frame.checkbox = None;
            frame.layer = Layer::Front;
        }
        let panels =
            containers::Projection::capture(desktop, &mut frames, canvas.editing, canvas.contrast);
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
            label_style: if canvas.contrast.is_some() {
                LabelStyle::Native
            } else {
                canvas.label_style
            },
            focused,
        })
    }

    fn is_cut(&self, id: usize) -> bool {
        self.cut.binary_search(&id).is_ok()
    }

    #[cfg(test)]
    fn damage(&self, old: &Self, area: Rect) -> Vec<Rect> {
        self.frame_damage(old, area).0
    }

    fn frame_damage(&self, old: &Self, area: Rect) -> (Vec<Rect>, bool) {
        if self.native != old.native
            || self.font != old.font
            || self.contrast != old.contrast
            || self.label_style != old.label_style
            || self.cut != old.cut
        {
            return (vec![area], false);
        }
        let mut dirty = Vec::new();
        let mut include = |r: Rect| {
            if let Some(clip) = intersection(r, area) {
                include_patch(&mut dirty, clip);
            }
        };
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
        band_damage(old.band, self.band, include);
        let light_only = dirty.is_empty() && self.wallpaper.is_some() && old.wallpaper.is_some();
        self.wallpaper_damage(old, area, &mut dirty);
        (dirty, light_only)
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
            Background::Preview => wallpaper(w, h),
            // Non-zero alpha makes empty pixels take mouse input without
            // replacing Explorer's wallpaper.
            Background::Transparent => vec![0x01000000; (w * h) as usize],
            Background::Solid(color) => vec![color; (w * h) as usize],
        };
        Ok(Self {
            dib,
            bounds,
            backdrop,
            wallpaper: None,
            preview: matches!(background, Background::Preview).then(backdrop::Preview::default),
            desktop_theme: matches!(background, Background::Transparent).then(HashMap::new),
            cut: Vec::new(),
            editing: None,
            labels: Labels::default(),
            containers: containers::Cache::default(),
            previous: None,
            pending: None,
            sparse: None,
            raster: 0,
            contrast: None,
            label_style: LabelStyle::Native,
        })
    }

    /// Crossfade two owned skies, 0 = dusk, 255 = dawn. The host drives
    /// progress; no wallpaper polling, timers or reads from the window.
    pub(crate) fn set_preview_light(&mut self, daylight: u8) {
        if self.contrast.is_none()
            && let Some(preview) = &mut self.preview
            && preview.set_light(&mut self.backdrop, self.dib.w, self.dib.h, daylight)
        {
            self.previous = None;
        }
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
        let mut scene = Scene::new(desktop, focused, self)?;
        images.prepare(&scene.frames);
        scene.textures = scene
            .frames
            .iter()
            .map(|f| images.serial(f.id, f.image_size))
            .collect();
        let mut sparse = None;
        let mut damage = self.previous.take().map(|old| {
            let (patches, light_only) = scene.frame_damage(&old, self.bounds);
            if light_only && self.pending.is_none() {
                sparse = upload::Patches::separated(&patches);
            }
            patches
        });
        self.relight(&scene, images, daylight, &mut damage)?;
        if let Some(patches) = damage {
            // Each patch restores the backdrop first, so overlaps never
            // double-blend translucent selection or ghost pixels.
            for clip in patches {
                self.paint(&scene, images, clip)?;
            }
            if sparse.is_some() {
                self.sparse = sparse;
            }
        } else {
            self.paint(&scene, images, self.bounds)?;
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
        let mut out = Paint {
            area: self.bounds,
            clip,
            data: self.dib.pixels(),
        };
        out.restore(clip, &self.backdrop);
        let frames = &scene.frames[..scene.panels.start];
        let split = if scene.panels.is_empty() {
            frames.len()
        } else {
            frames.partition_point(|f| !f.ghost)
        };
        self.paint_items(scene, images, clip, &frames[..split])?;
        let mut out = Paint {
            area: self.bounds,
            clip,
            data: self.dib.pixels(),
        };
        if let Some(c) = &scene.caption
            && intersection(c.rect, clip).is_some()
        {
            let (background, ink) = self.contrast.map_or((0xff142536, 0xffffffff), |palette| {
                (palette.window, palette.text)
            });
            let r = c.rect;
            let plate = scene.label_style.plate(c.dpi, 0);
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
            out.image(&label, r.left, r.top, label.w, label.h, 255);
        }
        self.paint_panels(scene, images, clip)?;
        if split < frames.len() {
            self.paint_items(scene, images, clip, &frames[split..])?;
        }
        if let Some(band) = scene.band {
            let mut out = Paint {
                area: self.bounds,
                clip,
                data: self.dib.pixels(),
            };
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
        let mut out = Paint {
            area: self.bounds,
            clip,
            data: self.dib.pixels(),
        };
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
            let Some(part) = intersection(area, clip) else {
                continue;
            };
            out.clip = part;
            if pass == Pass::Image || f.layer == Layer::Unfolded && !f.ghost {
                // Rebuild this region over the original background, even
                // through the transparent corners of an imported image.
                out.restore(r, &self.backdrop);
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
            if let Some(c) = self.contrast
                && !f.ghost
            {
                out.fill(r, if f.selected { c.highlight } else { c.window });
                if f.hot {
                    out.edge(r, if f.selected { c.active_text } else { c.text });
                }
            } else if let Some(theme) = &theme {
                theme.highlight(&mut out, f);
            } else if !f.ghost && (f.selected || f.hot) {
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
                let image = images.peek(f.id, f.image_size);
                out.icon(image, f.icon, if scene.is_cut(f.id) { 107 } else { alpha });
            }
            if pass != Pass::Image
                && !f.lines.is_empty()
                && scene.caption.as_ref().is_none_or(|c| !c.replaces(f))
            {
                let width = f.label.right - f.label.left + 4;
                let plate = scene.label_style.plate(f.dpi, f.label.left - r.left);
                let key = (
                    scene.native,
                    f.dpi,
                    f.line_px,
                    width,
                    f.lines.clone(),
                    f.clipped,
                    ink,
                    plate,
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
                    let bytes = mask.data.len() * 4;
                    if bytes > LABEL_BYTES {
                        temporary = mask;
                        &temporary
                    } else {
                        if self.labels.masks.len() >= 8192
                            || self.labels.bytes + bytes > LABEL_BYTES
                        {
                            self.labels.masks.clear();
                            self.labels.bytes = 0;
                        }
                        self.labels.bytes += bytes;
                        self.labels.masks.entry(key).or_insert(mask)
                    }
                };
                let height = f.label.bottom - f.label.top + 4;
                let width = ((label.w * height + label.h / 2) / label.h).max(1);
                out.image(
                    label,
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
                out.check(
                    box_rect,
                    f.selected,
                    theme.and_then(|t| t.checkbox(f.selected)),
                );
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

struct Paint<'a> {
    area: Rect,
    clip: Rect,
    data: &'a mut [u32],
}

// Hand Shell exactly the bitmap footprint under the pointer. A thumbnail
// or the stock fallback need not have the dimensions of the displayed icon.
pub(crate) fn drag_bitmap(image: &Image, size: i32) -> Image {
    let area = Rect {
        left: 0,
        top: 0,
        right: size,
        bottom: size,
    };
    let mut data = vec![0; (size * size) as usize];
    Paint {
        area,
        clip: area,
        data: &mut data,
    }
    .icon(image, area, 255);
    Image {
        w: size,
        h: size,
        data,
    }
}

impl Paint<'_> {
    fn icon(&mut self, image: &Image, r: Rect, alpha: u32) {
        let size = r.right - r.left;
        let max = image.w.max(image.h);
        let (w, h) = (image.w * size / max, image.h * size / max);
        self.image(
            image,
            r.left + (size - w) / 2,
            r.top + (size - h) / 2,
            w,
            h,
            alpha,
        );
    }

    fn restore(&mut self, r: Rect, backdrop: &[u32]) {
        let Some(r) = intersection(r, self.clip) else {
            return;
        };
        let a = self.area;
        for y in r.top..r.bottom {
            let row = (y - a.top) * (a.right - a.left);
            let span = (row + r.left - a.left) as usize..(row + r.right - a.left) as usize;
            self.data[span.clone()].copy_from_slice(&backdrop[span]);
        }
    }

    fn fill(&mut self, r: Rect, color: u32) {
        let Some(r) = intersection(r, self.clip) else {
            return;
        };
        let a = self.area;
        let (left, right) = (r.left.max(a.left), r.right.min(a.right));
        if left >= right {
            return;
        }
        for y in r.top.max(a.top)..r.bottom.min(a.bottom) {
            let row = (y - a.top) * (a.right - a.left);
            let pixels =
                &mut self.data[(row + left - a.left) as usize..(row + right - a.left) as usize];
            for p in pixels {
                *p = over(*p, color);
            }
        }
    }
    fn dot(&mut self, x: i32, y: i32, color: u32) {
        let a = self.area;
        if self.clip.contains(crate::model::Point { x, y }) {
            let p = &mut self.data[((y - a.top) * (a.right - a.left) + (x - a.left)) as usize];
            *p = over(*p, color);
        }
    }
    fn edge(&mut self, r: Rect, color: u32) {
        for x in r.left.max(self.clip.left)..r.right.min(self.clip.right) {
            self.dot(x, r.top, color);
            self.dot(x, r.bottom - 1, color);
        }
        for y in (r.top + 1).max(self.clip.top)..(r.bottom - 1).min(self.clip.bottom) {
            self.dot(r.left, y, color);
            self.dot(r.right - 1, y, color);
        }
    }
    fn focus(&mut self, r: Rect) {
        // The desktop inverts alternate RGB samples on the transparent
        // list-view buffer, before compositing it over the wallpaper.
        let a = self.area;
        let mut mark = |x: i32, y: i32| {
            if (x + y) & 1 != 0 && self.clip.contains(crate::model::Point { x, y }) {
                let pixel =
                    &mut self.data[((y - a.top) * (a.right - a.left) + (x - a.left)) as usize];
                let rgb = *pixel ^ 0xffffff;
                // Keep the DWM source premultiplied even if inversion made
                // a component brighter than the original alpha.
                let alpha = rgb.to_be_bytes().into_iter().max().unwrap();
                *pixel = (u32::from(alpha) << 24) | (rgb & 0xffffff);
            }
        };
        for x in r.left + 1..r.right - 1 {
            mark(x, r.top + 1);
            mark(x, r.bottom - 2);
        }
        for y in r.top + 2..r.bottom - 2 {
            mark(r.left + 1, y);
            mark(r.right - 2, y);
        }
    }
    fn image(&mut self, image: &Image, left: i32, top: i32, w: i32, h: i32, alpha: u32) {
        let dest = Rect {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
        let Some(r) = intersection(dest, self.clip) else {
            return;
        };
        // A thin patch may only cut through one column of an icon. Keep
        // sampling relative to the *original* footprint, not the clipped one.
        let a = self.area;
        let width = (r.right - r.left) as usize;
        for y in r.top..r.bottom {
            let source = (y - top) * image.h / h * image.w;
            let at = ((y - a.top) * (a.right - a.left) + (r.left - a.left)) as usize;
            let row = &mut self.data[at..at + width];
            for (x, out) in (r.left - left..r.right - left).zip(row) {
                let u = if image.w == w { x } else { x * image.w / w };
                let pixel = image.data[(source + u) as usize];
                if pixel >> 24 != 0 {
                    let ink = if alpha == 255 {
                        pixel
                    } else {
                        fade(pixel, alpha)
                    };
                    *out = over(*out, ink);
                }
            }
        }
    }
    fn check(&mut self, r: Rect, checked: bool, mask: Option<&Image>) {
        let side = r.right - r.left;
        if let Some(mask) = mask {
            if side >= mask.w {
                self.image(mask, r.left, r.top, side, side, 255);
            } else if let Some(part) = intersection(r, self.clip) {
                // The theme has a one-pixel outline. Map both endpoints
                // when shrinking it, or the right and bottom edges vanish.
                let last = (side - 1).max(1);
                let sample = |n: i32| (n * (mask.w - 1) + last / 2) / last;
                for y in part.top..part.bottom {
                    let row = sample(y - r.top) * mask.w;
                    for x in part.left..part.right {
                        self.dot(x, y, mask.data[(row + sample(x - r.left)) as usize]);
                    }
                }
            }
            return;
        }
        self.fill(r, 0xffffffff);
        self.edge(r, 0xff606060);
        if !checked {
            return;
        }
        for x in side / 6..side - side / 6 {
            let y = side * 7 / 10 - (x - side * 2 / 5).abs();
            for offset in 0..(side / 10).max(1) {
                self.dot(r.left + x, r.top + y + offset, 0xff303030);
            }
        }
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
