//! One physical-pixel layout drives both the Rust surface and its input.
use crate::{
    Result, desktop::{Background, Profile, Raster}, fixture::Entry,
    input::{Input, Item, Point, Rect},
};
use std::collections::BTreeMap;
use windows::{
    Win32::{
        Foundation::{D2DERR_RECREATE_TARGET, HWND},
        Graphics::{
            Direct2D::{Common::*, *}, DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
        System::Ole::*,
        UI::Shell::{DWPOS_CENTER, DWPOS_FILL, DWPOS_FIT, DWPOS_SPAN, DWPOS_TILE},
    },
    core::{PCWSTR, w},
};
use windows_numerics::Vector2;

fn rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 }
}
fn offset(r: Rect, by: Point) -> Rect {
    Rect { left: r.left + by.x, top: r.top + by.y, right: r.right + by.x, bottom: r.bottom + by.y }
}
fn color(red: u8, green: u8, blue: u8, alpha: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: red as f32 / 255., g: green as f32 / 255., b: blue as f32 / 255., a: alpha as f32 / 255. }
}

pub(crate) struct Text {
    factory: IDWriteFactory,
    format: IDWriteTextFormat,
    ellipsis: IDWriteInlineObject,
    line: i32,
}
struct Label {
    layout: IDWriteTextLayout,
    /// Actual centered text metrics, not the whole cell.
    width: i32,
    height: i32,
    lines: u32,
}
impl Text {
    pub fn new(profile: &Profile) -> Result<Self> {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let font = profile.font;
            let fallback = font.lfFaceName[0] == 0;
            let family = if fallback { w!("Segoe UI") } else { PCWSTR(font.lfFaceName.as_ptr()) };
            let size = if fallback { profile.px(12) } else { font.lfHeight.abs().max(8) };
            let format = factory.CreateTextFormat(
                family, None, DWRITE_FONT_WEIGHT(font.lfWeight.clamp(100, 999)),
                if font.lfItalic == 0 { DWRITE_FONT_STYLE_NORMAL } else { DWRITE_FONT_STYLE_ITALIC },
                DWRITE_FONT_STRETCH_NORMAL, size as f32, w!("zh-CN"),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            let ellipsis = factory.CreateEllipsisTrimmingSign(&format)?;
            let line = Self::probe(&factory, &format)?;
            Ok(Self { factory, format, ellipsis, line })
        }
    }

    fn probe(factory: &IDWriteFactory, format: &IDWriteTextFormat) -> Result<i32> {
        let name = ['测' as u16, 'M' as u16];
        unsafe {
            let layout = factory.CreateGdiCompatibleTextLayout(&name, format, 256., 256., 1., None, false)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(metrics.height.ceil().max(1.) as i32)
        }
    }

    fn label(&self, name: &str, width: i32, lines: i32, underline: bool) -> Result<Label> {
        let utf16: Vec<_> = name.encode_utf16().collect();
        let height = (lines * self.line).max(1);
        unsafe {
            let layout = self.factory.CreateGdiCompatibleTextLayout(
                &utf16, &self.format, width as f32, height as f32, 1., None, false,
            )?;
            layout.SetTrimming(
                &DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 },
                &self.ellipsis,
            )?;
            if underline {
                layout.SetUnderline(true, DWRITE_TEXT_RANGE { startPosition: 0, length: utf16.len() as u32 })?;
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(Label {
                layout, width: (metrics.width.ceil() as i32).clamp(1, width),
                height: (metrics.height.ceil() as i32).clamp(1, height),
                lines: metrics.lineCount,
            })
        }
    }
}

pub(crate) struct Visual {
    pub item: Item,
    normal: Label,
    expanded: Label,
    underlined: Option<Label>,
    origin: Point,
    width: i32,
}
impl Visual {
    pub fn new(entry: &Entry, cell: Point, profile: &Profile, text: &Text) -> Result<Self> {
        let left = cell.x + profile.inset.x;
        let top = cell.y + profile.inset.y;
        let icon = Rect { left, top, right: left + profile.icon, bottom: top + profile.icon };
        let width = (profile.grid.step.x - profile.px(6)).max(1);
        let label_x = cell.x + (profile.grid.step.x - width) / 2;
        let label_y = icon.bottom + profile.px(2);
        let expanded_lines = ((profile.grid.bounds.bottom - label_y) / text.line).clamp(2, 16);
        let normal = text.label(&entry.name, width, 2, false)?;
        let expanded = text.label(&entry.name, width, expanded_lines, false)?;
        let underlined = profile.limits.single_click.then(|| text.label(&entry.name, width, 2, true)).transpose()?;
        let origin = Point { x: label_x, y: label_y };
        let label = Self::bounds(&normal, width, origin);
        Ok(Self { item: Item { id: entry.id, icon, label, cell, folder: entry.folder }, normal, expanded, underlined, origin, width })
    }
    fn bounds(label: &Label, width: i32, origin: Point) -> Rect {
        let left = origin.x + (width - label.width) / 2;
        Rect { left, top: origin.y, right: left + label.width, bottom: origin.y + label.height }
    }
    pub fn hit(&self, input: &Input) -> Item {
        Item { label: Self::bounds(self.label(input, false), self.width, self.origin), ..self.item }
    }
    pub fn lines(&self, input: &Input) -> u32 {
        self.label(input, false).lines
    }
    fn label(&self, input: &Input, hot: bool) -> &Label {
        if input.selected().contains(&self.item.id) && input.focus() == Some(self.item.id) {
            &self.expanded
        } else if hot {
            self.underlined.as_ref().unwrap_or(&self.normal)
        } else {
            &self.normal
        }
    }
}

pub(crate) struct Render {
    factory: ID2D1Factory,
    device: Option<Device>,
}
struct Device {
    target: ID2D1HwndRenderTarget,
    ink: ID2D1SolidColorBrush,
    wallpaper: Option<ID2D1Bitmap>,
    icons: BTreeMap<usize, ID2D1Bitmap>,
}
impl Render {
    pub fn new() -> Result<Self> {
        Ok(Self { factory: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? }, device: None })
    }
    pub fn reset(&mut self) { self.device = None; }
    pub fn draw(&mut self, window: HWND, scene: &Scene<'_>) -> Result<()> {
        let w = scene.profile.grid.bounds.right as u32;
        let h = scene.profile.grid.bounds.bottom as u32;
        if w == 0 || h == 0 { return Ok(()); }
        if self.device.is_none() {
            let target = unsafe {
                self.factory.CreateHwndRenderTarget(
                    &D2D1_RENDER_TARGET_PROPERTIES {
                        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                        dpiX: 96., dpiY: 96.,
                        ..Default::default()
                    },
                    &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                        hwnd: window, pixelSize: D2D_SIZE_U { width: w, height: h },
                        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                    },
                )?
            };
            self.device = Some(Device::new(target, scene)?);
        }
        let device = self.device.as_ref().unwrap();
        match device.draw(scene) {
            Err(error) if error.code() == D2DERR_RECREATE_TARGET => {
                self.reset();
                unsafe { let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(window), None, false); }
                Ok(())
            }
            other => Ok(other?),
        }
    }
}

pub(crate) struct Scene<'a> {
    pub profile: &'a Profile,
    pub background: &'a Background,
    pub entries: &'a [Entry],
    pub visuals: &'a [Visual],
    pub input: &'a Input,
    pub pointer: Option<Point>,
    pub active: bool,
    pub effect: DROPEFFECT,
}
impl Scene<'_> {
    pub fn hot(&self) -> Option<usize> {
        if self.input.drag().is_some() || !self.active { return None; }
        let point = self.pointer?;
        self.visuals.iter().rev().find_map(|v| {
            let hit = v.hit(self.input);
            (hit.icon.contains(point) || hit.label.contains(point)).then_some(hit.id)
        })
    }
}

impl Device {
    fn new(target: ID2D1HwndRenderTarget, scene: &Scene<'_>) -> Result<Self> {
        unsafe {
            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let ink = target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let wallpaper = scene.background.image.as_ref().map(|image| Self::upload(&target, image)).transpose()?;
            let icons = scene.entries.iter().map(|entry| Ok((entry.id, Self::upload(&target, &entry.icon)?)))
                .collect::<Result<_>>()?;
            Ok(Self { target, ink, wallpaper, icons })
        }
    }

    fn upload(target: &ID2D1HwndRenderTarget, image: &Raster) -> Result<ID2D1Bitmap> {
        Ok(unsafe {
            target.CreateBitmap(D2D_SIZE_U { width: image.width, height: image.height },
                Some(image.bytes.as_ptr().cast()), image.width * 4,
                &D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                }, dpiX: 96., dpiY: 96. })?
        })
    }
    fn fill(&self, r: Rect, ink: D2D1_COLOR_F) {
        unsafe { self.ink.SetColor(&ink); self.target.FillRectangle(&rect(r), &self.ink); }
    }
    fn border(&self, r: Rect, ink: D2D1_COLOR_F) {
        let mut r = rect(r);
        r.left += 0.5; r.top += 0.5; r.right -= 0.5; r.bottom -= 0.5;
        unsafe { self.ink.SetColor(&ink); self.target.DrawRectangle(&r, &self.ink, 1., None); }
    }
    fn background(&self, background: &Background) {
        let value = background.color.0;
        unsafe { self.target.Clear(Some(&color(value as u8, (value >> 8) as u8, (value >> 16) as u8, 255))); }
        let Some(bitmap) = &self.wallpaper else { return };
        let size = unsafe { bitmap.GetPixelSize() };
        let (iw, ih) = (size.width as f32, size.height as f32);
        let area = background.image_area;
        let (aw, ah) = ((area.right - area.left) as f32, (area.bottom - area.top) as f32);
        let draw = |x: f32, y: f32, w: f32, h: f32| unsafe {
            self.target.DrawBitmap(bitmap, Some(&D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }),
                1., D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        };
        if background.style == DWPOS_TILE {
            for y in (area.top..area.bottom).step_by(size.height as usize) {
                for x in (area.left..area.right).step_by(size.width as usize) { draw(x as f32, y as f32, iw, ih); }
            }
            return;
        }
        let (w, h) = if background.style == DWPOS_CENTER { (iw, ih) }
            else if background.style == DWPOS_FILL || background.style == DWPOS_SPAN {
                let factor = (aw / iw).max(ah / ih); (iw * factor, ih * factor)
            } else if background.style == DWPOS_FIT {
                let factor = (aw / iw).min(ah / ih); (iw * factor, ih * factor)
            } else { (aw, ah) };
        draw(area.left as f32 + (aw - w) / 2., area.top as f32 + (ah - h) / 2., w, h);
    }
    fn draw(&self, scene: &Scene<'_>) -> windows::core::Result<()> {
        unsafe { self.target.BeginDraw(); }
        self.background(scene.background);
        let hot = scene.hot();
        let drag = scene.input.drag();
        // The expanded selected label belongs in front of neighboring icons.
        let expanded = scene.input.focus().filter(|id| scene.input.selected().contains(id));
        for visual in scene.visuals.iter().filter(|v| expanded != Some(v.item.id)).chain(
            scene.visuals.iter().filter(|v| expanded == Some(v.item.id)),
        ) {
            let id = visual.item.id;
            let selected = scene.input.selected().contains(&id);
            let folder_target = drag.is_some_and(|drag| drag.target == Some(id)) && scene.effect != DROPEFFECT_NONE;
            let hot = hot == Some(id);
            self.item(visual, scene, Appearance {
                selected, hot, folder_target,
                opacity: if drag.is_some() && selected { 0.45 } else { 1. },
                ..Default::default()
            });
        }
        if let Some(marquee) = scene.input.marquee() {
            self.fill(marquee, color(0, 120, 215, 48));
            self.border(marquee, color(0, 120, 215, 255));
        }
        if let Some(drag) = drag {
            for placement in &drag.placements {
                if let Some(item) = scene.visuals.iter().find(|v| v.item.id == placement.id) {
                    let delta = Point { x: placement.cell.x - item.item.cell.x, y: placement.cell.y - item.item.cell.y };
                    let tile = Self::tile(item, scene);
                    self.border(offset(tile, delta), color(190, 222, 246, 145));
                }
            }
            for visual in scene.visuals.iter().filter(|v| scene.input.selected().contains(&v.item.id)) {
                self.item(visual, scene, Appearance { opacity: 0.73, shift: drag.delta, ..Default::default() });
            }
            if let Some(point) = scene.pointer {
                self.badge(point, scene);
            }
        }
        unsafe { self.target.EndDraw(None, None) }
    }
    fn tile(visual: &Visual, scene: &Scene<'_>) -> Rect {
        let p = scene.profile;
        let label = visual.hit(scene.input).label;
        Rect {
            left: visual.item.cell.x + p.px(1),
            top: visual.item.icon.top - p.px(1),
            right: visual.item.cell.x + p.grid.step.x - p.px(1),
            bottom: label.bottom + p.px(2),
        }
    }
    fn item(&self, visual: &Visual, scene: &Scene<'_>, style: Appearance) {
        if style.selected || style.hot || style.folder_target {
            let tile = offset(Self::tile(visual, scene), style.shift);
            let (fill, frame) = if style.folder_target {
                (color(65, 152, 223, 105), color(170, 220, 255, 180))
            } else if style.selected && !scene.active {
                (color(190, 206, 222, 47), color(192, 211, 230, 88))
            } else if style.selected {
                (color(60, 148, 221, if style.hot { 110 } else { 93 }), color(156, 213, 249, 178))
            } else {
                (color(172, 211, 245, 48), color(190, 220, 245, 118))
            };
            self.fill(tile, fill);
            self.border(tile, frame);
        }
        let label = visual.label(scene.input, style.hot);
        let origin = visual.origin;
        let alpha = (style.opacity * 255.) as u8;
        unsafe {
            if let Some(icon) = self.icons.get(&visual.item.id) {
                self.target.DrawBitmap(icon, Some(&rect(offset(visual.item.icon, style.shift))), style.opacity,
                    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            }
            let x = (origin.x + style.shift.x) as f32;
            let y = (origin.y + style.shift.y) as f32;
            let shadow = scene.profile.px(1).max(1) as f32;
            for (dx, dy, amount) in [(0., shadow, 195), (-1., shadow, 65), (1., shadow, 85), (0., shadow + 1., 110)] {
                self.ink.SetColor(&color(0, 0, 0, (amount as f32 * style.opacity) as u8));
                self.target.DrawTextLayout(Vector2 { X: x + dx, Y: y + dy }, &label.layout, &self.ink, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            self.ink.SetColor(&color(255, 255, 255, alpha));
            self.target.DrawTextLayout(Vector2 { X: x, Y: y }, &label.layout, &self.ink, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
    fn badge(&self, point: Point, scene: &Scene<'_>) {
        let target = scene.input.drag().and_then(|drag| drag.target);
        let glyph = if scene.effect.contains(DROPEFFECT_COPY) { Some('+') }
            else if scene.effect.contains(DROPEFFECT_LINK) { Some('↗') }
            else if target.is_some() && scene.effect == DROPEFFECT_NONE { Some('×') } else { None };
        let Some(glyph) = glyph else { return };
        let p = scene.profile;
        let width = p.px(13);
        let r = Rect { left: point.x + p.px(12), top: point.y + p.px(14),
            right: point.x + p.px(12) + width, bottom: point.y + p.px(14) + width };
        self.fill(r, if glyph == '×' { color(130, 42, 42, 255) } else { color(30, 106, 164, 255) });
        self.border(r, color(255, 255, 255, 255));
        let line = |x1: i32, y1: i32, x2: i32, y2: i32| unsafe {
            let v = |x: i32, y: i32| Vector2 { X: (r.left + p.px(x)) as f32, Y: (r.top + p.px(y)) as f32 };
            self.target.DrawLine(v(x1, y1), v(x2, y2), &self.ink, p.px(1).max(1) as f32, None);
        };
        match glyph {
            '+' => { line(3, 6, 10, 6); line(6, 3, 6, 10); }
            '↗' => { line(3, 9, 9, 3); line(5, 3, 10, 3); line(9, 3, 9, 8); }
            _ => { line(3, 3, 10, 10); line(10, 3, 3, 10); }
        }
    }
}

#[derive(Default)]
struct Appearance {
    selected: bool,
    hot: bool,
    folder_target: bool,
    opacity: f32,
    shift: Point,
}
