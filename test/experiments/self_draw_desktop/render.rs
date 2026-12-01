//! One physical-pixel layout drives both the Rust surface and its input.
use crate::{
    Result,
    desktop::{Background, Profile, Raster},
    fixture::Entry,
    input::{Input, Item, Point, Rect},
};
use std::collections::BTreeMap;
use windows::{
    Win32::{
        Foundation::{D2DERR_RECREATE_TARGET, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
        System::Ole::*,
        UI::Shell::{DWPOS_CENTER, DWPOS_FILL, DWPOS_FIT, DWPOS_SPAN, DWPOS_TILE},
    },
    core::{Interface, PCWSTR, w},
};
use windows_numerics::Vector2;

#[path = "render/layered.rs"]
mod layered;

fn rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left as f32,
        top: r.top as f32,
        right: r.right as f32,
        bottom: r.bottom as f32,
    }
}
fn offset(r: Rect, by: Point) -> Rect {
    Rect {
        left: r.left + by.x,
        top: r.top + by.y,
        right: r.right + by.x,
        bottom: r.bottom + by.y,
    }
}
fn color(red: u8, green: u8, blue: u8, alpha: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: red as f32 / 255.,
        g: green as f32 / 255.,
        b: blue as f32 / 255.,
        a: alpha as f32 / 255.,
    }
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
    clipped: bool,
}
impl Text {
    pub fn new(profile: &Profile) -> Result<Self> {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let font = profile.font;
            let fallback = font.lfFaceName[0] == 0;
            let family = if fallback {
                w!("Segoe UI")
            } else {
                PCWSTR(font.lfFaceName.as_ptr())
            };
            let size = if fallback {
                profile.px(12)
            } else {
                font.lfHeight.abs().max(8)
            };
            let format = factory.CreateTextFormat(
                family,
                None,
                DWRITE_FONT_WEIGHT(font.lfWeight.clamp(100, 999)),
                if font.lfItalic == 0 {
                    DWRITE_FONT_STYLE_NORMAL
                } else {
                    DWRITE_FONT_STYLE_ITALIC
                },
                DWRITE_FONT_STRETCH_NORMAL,
                size as f32,
                w!("zh-CN"),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            let ellipsis = factory.CreateEllipsisTrimmingSign(&format)?;
            let line = Self::probe(&factory, &format)?;
            Ok(Self {
                factory,
                format,
                ellipsis,
                line,
            })
        }
    }

    fn probe(factory: &IDWriteFactory, format: &IDWriteTextFormat) -> Result<i32> {
        let name = ['测' as u16, 'M' as u16];
        unsafe {
            let layout = factory
                .CreateGdiCompatibleTextLayout(&name, format, 256., 256., 1., None, false)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(metrics.height.ceil().max(1.) as i32)
        }
    }

    fn label(&self, name: &str, width: i32, lines: i32, underline: bool) -> Result<Label> {
        // Explorer allows an extension to break after the full stop when
        // following a CJK name. DirectWrite's alphabetic punctuation rule
        // otherwise pulls the last ideograph down with the extension.
        let mut text: Vec<_> = match name.rsplit_once('.') {
            Some((stem, ext)) if stem.chars().last().is_some_and(is_cjk) => stem
                .encode_utf16()
                .chain([b'.' as u16, 0x200b])
                .chain(ext.encode_utf16())
                .collect(),
            _ => name.encode_utf16().collect(),
        };
        let height = (lines * self.line).max(1);
        unsafe {
            let create = |text: &[u16], lwidth: f32, lheight: f32| {
                self.factory.CreateGdiCompatibleTextLayout(
                    text,
                    &self.format,
                    lwidth,
                    lheight,
                    1.,
                    None,
                    false,
                )
            };
            let full = create(&text, width as f32, 8192.)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            full.GetMetrics(&mut metrics)?;
            // DirectWrite may keep additional wrapped lines below maxHeight
            // without adding an ellipsis. Fit an explicit final visible line.
            let clipped = metrics.lineCount > lines as u32;
            if clipped {
                let mut full_lines =
                    vec![DWRITE_LINE_METRICS::default(); metrics.lineCount as usize];
                let mut count = 0;
                full.GetLineMetrics(Some(&mut full_lines), &mut count)?;
                let last = (lines - 1) as usize;
                let start = full_lines[..last]
                    .iter()
                    .map(|line| line.length as usize)
                    .sum::<usize>();
                let end = start
                    + (full_lines[last].length - full_lines[last].trailingWhitespaceLength)
                        as usize;
                let mut tail = text[start..end].to_vec();
                text.truncate(start);
                if !text.is_empty() && text.last() != Some(&10) {
                    text.push(10);
                }
                loop {
                    tail.push('…' as u16);
                    let line = create(&tail, 8192., height as f32)?;
                    line.GetMetrics(&mut metrics)?;
                    if metrics.width <= width as f32 || tail.len() == 1 {
                        break;
                    }
                    tail.pop();
                    if tail
                        .pop()
                        .is_some_and(|word| (0xdc00..=0xdfff).contains(&word))
                        && tail
                            .last()
                            .is_some_and(|word| (0xd800..=0xdbff).contains(word))
                    {
                        tail.pop();
                    }
                }
                text.extend(tail);
            }
            let layout = create(&text, width as f32, height as f32)?;
            layout.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                },
                &self.ellipsis,
            )?;
            if underline {
                layout.SetUnderline(
                    true,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: text.len() as u32,
                    },
                )?;
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(Label {
                layout,
                width: (metrics.width.ceil() as i32).clamp(1, width),
                height: (metrics.height.ceil() as i32).clamp(1, height),
                lines: metrics.lineCount.min(lines as u32),
                clipped,
            })
        }
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{20000}'..='\u{323af}')
}

pub(crate) struct Visual {
    pub item: Item,
    pub icon: Rect,
    normal: Label,
    expanded: Label,
    underlined: Option<Label>,
    origin: Point,
    width: i32,
    label_pad: i32,
    label_max: i32,
}
impl Visual {
    pub fn new(entry: &Entry, cell: Point, profile: &Profile, text: &Text) -> Result<Self> {
        let left = cell.x + profile.inset.x;
        let top = cell.y + profile.inset.y;
        let icon = Rect {
            left,
            top,
            right: left + profile.icon,
            bottom: top + profile.icon,
        };
        let width = (profile.grid.step.x - profile.px(4)).max(1);
        let label_x = cell.x + (profile.grid.step.x - width) / 2;
        let label_y = icon.bottom + profile.px(2);
        let expanded_lines = ((profile.grid.bounds.bottom - label_y) / text.line).clamp(2, 16);
        let normal = text.label(&entry.name, width, 2, false)?;
        let expanded = text.label(&entry.name, width, expanded_lines, false)?;
        let underlined = profile
            .limits
            .single_click
            .then(|| text.label(&entry.name, width, 2, true))
            .transpose()?;
        let origin = Point {
            x: label_x,
            y: label_y,
        };
        let label_pad = profile.px(1);
        let label_max = profile.grid.step.x - profile.px(2);
        let icon_hit = Rect {
            left: cell.x,
            top: icon.top - profile.px(1),
            right: cell.x + profile.grid.step.x - 1,
            bottom: icon.bottom + profile.px(1),
        };
        let label = Self::bounds(&normal, width, origin, label_pad, label_max);
        Ok(Self {
            item: Item {
                id: entry.id,
                icon: icon_hit,
                label,
                cell,
                folder: entry.folder,
            },
            icon,
            normal,
            expanded,
            underlined,
            origin,
            width,
            label_pad,
            label_max,
        })
    }
    fn bounds(label: &Label, width: i32, origin: Point, pad: i32, max: i32) -> Rect {
        let label_width = if label.clipped {
            max
        } else {
            (label.width + 2 * pad).min(max)
        };
        let left = origin.x + (width - label_width).div_euclid(2);
        Rect {
            left,
            top: origin.y,
            right: left + label_width,
            bottom: origin.y + label.height + pad,
        }
    }
    pub fn hit(&self, input: &Input) -> Item {
        let mut label = self.label_bounds(input);
        // The one physical pixel between the visible rectangles is still
        // label hit territory on the native list.
        if label.top > self.item.icon.bottom {
            label.top = self.item.icon.bottom;
        }
        Item { label, ..self.item }
    }
    pub fn label_bounds(&self, input: &Input) -> Rect {
        Self::bounds(
            self.label(input, false),
            self.width,
            self.origin,
            self.label_pad,
            self.label_max,
        )
    }
    pub fn lines(&self, input: &Input) -> u32 {
        self.label(input, false).lines
    }
    pub fn checkbox(&self, profile: &Profile) -> Option<Rect> {
        profile.checkboxes.then(|| {
            let edge = profile.px(13).min(profile.icon);
            Rect {
                left: self.icon.left,
                top: self.icon.top,
                right: self.icon.left + edge,
                bottom: self.icon.top + edge,
            }
        })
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
    layered: Option<layered::Layer>,
}
struct Device {
    target: ID2D1RenderTarget,
    opaque: bool,
    ink: ID2D1SolidColorBrush,
    wallpaper: Option<ID2D1Bitmap>,
    icons: BTreeMap<usize, ID2D1Bitmap>,
}
impl Render {
    pub fn new() -> Result<Self> {
        Ok(Self {
            factory: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? },
            device: None,
            layered: None,
        })
    }
    pub fn reset(&mut self) {
        self.device = None;
        self.layered = None;
    }
    pub fn replace_icon(&mut self, id: usize, image: &Raster) -> Result<()> {
        if let Some(device) = &mut self.device {
            match Device::upload(&device.target, image) {
                Ok(uploaded) => {
                    device.icons.insert(id, uploaded);
                }
                Err(error)
                    if error
                        .downcast_ref::<windows::core::Error>()
                        .is_some_and(|native| native.code() == D2DERR_RECREATE_TARGET) =>
                {
                    self.reset()
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
    pub fn draw(&mut self, window: HWND, scene: &Scene<'_>, live: bool) -> Result<()> {
        let w = scene.profile.grid.bounds.right as u32;
        let h = scene.profile.grid.bounds.bottom as u32;
        if w == 0 || h == 0 {
            return Ok(());
        }
        if self.device.is_none() {
            let target: ID2D1RenderTarget = if live {
                let layer = layered::Layer::new(&self.factory, w, h)?;
                let target = layer.target.cast()?;
                self.layered = Some(layer);
                target
            } else {
                unsafe {
                    self.factory
                        .CreateHwndRenderTarget(
                            &D2D1_RENDER_TARGET_PROPERTIES {
                                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                                pixelFormat: D2D1_PIXEL_FORMAT {
                                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                                },
                                dpiX: 96.,
                                dpiY: 96.,
                                ..Default::default()
                            },
                            &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                                hwnd: window,
                                pixelSize: D2D_SIZE_U {
                                    width: w,
                                    height: h,
                                },
                                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                            },
                        )?
                        .cast()?
                }
            };
            self.device = Some(Device::new(target, scene, !live)?);
        }
        let device = self.device.as_ref().unwrap();
        if let Some(layered) = &self.layered {
            layered.bind()?;
            device.draw(scene)?;
            return layered.publish(window);
        }
        match device.draw(scene) {
            Err(error) if error.code() == D2DERR_RECREATE_TARGET => {
                self.reset();
                unsafe {
                    let _ =
                        windows::Win32::Graphics::Gdi::InvalidateRect(Some(window), None, false);
                }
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
        if self.input.drag().is_some() || !self.active {
            return None;
        }
        let point = self.pointer?;
        let items: Vec<_> = self.visuals.iter().map(|v| v.hit(self.input)).collect();
        self.input.hit(
            &crate::input::Layout {
                items: &items,
                grid: self.profile.grid,
            },
            point,
        )
    }
}

impl Device {
    fn new(target: ID2D1RenderTarget, scene: &Scene<'_>, opaque: bool) -> Result<Self> {
        unsafe {
            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let ink = target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let wallpaper = scene
                .background
                .image
                .as_ref()
                .map(|image| Self::upload(&target, image))
                .transpose()?;
            let icons = scene
                .entries
                .iter()
                .map(|entry| Ok((entry.id, Self::upload(&target, &entry.icon)?)))
                .collect::<Result<_>>()?;
            Ok(Self {
                target,
                opaque,
                ink,
                wallpaper,
                icons,
            })
        }
    }

    fn upload(target: &ID2D1RenderTarget, image: &Raster) -> Result<ID2D1Bitmap> {
        Ok(unsafe {
            target.CreateBitmap(
                D2D_SIZE_U {
                    width: image.width,
                    height: image.height,
                },
                Some(image.bytes.as_ptr().cast()),
                image.width * 4,
                &D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                },
            )?
        })
    }
    fn fill(&self, r: Rect, ink: D2D1_COLOR_F) {
        unsafe {
            self.ink.SetColor(&ink);
            self.target.FillRectangle(&rect(r), &self.ink);
        }
    }
    fn border(&self, r: Rect, ink: D2D1_COLOR_F) {
        let mut r = rect(r);
        r.left += 0.5;
        r.top += 0.5;
        r.right -= 0.5;
        r.bottom -= 0.5;
        unsafe {
            self.ink.SetColor(&ink);
            self.target.DrawRectangle(&r, &self.ink, 1., None);
        }
    }
    fn background(&self, background: &Background) {
        if !self.opaque {
            // A fully transparent layered HWND is omitted from hit-testing.
            // One alpha quantum retains the native wallpaper while keeping
            // blank-space marquee and context clicks inside this same layer.
            unsafe {
                self.target.Clear(Some(&color(0, 0, 0, 1)));
            }
            return;
        }
        let value = background.color.0;
        unsafe {
            self.target.Clear(Some(&color(
                value as u8,
                (value >> 8) as u8,
                (value >> 16) as u8,
                255,
            )));
        }
        let Some(bitmap) = &self.wallpaper else {
            return;
        };
        let size = unsafe { bitmap.GetPixelSize() };
        let (iw, ih) = (size.width as f32, size.height as f32);
        let area = background.image_area;
        let (aw, ah) = (
            (area.right - area.left) as f32,
            (area.bottom - area.top) as f32,
        );
        let draw = |x: f32, y: f32, w: f32, h: f32| unsafe {
            self.target.DrawBitmap(
                bitmap,
                Some(&D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                }),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        };
        if background.style == DWPOS_TILE {
            for y in (area.top..area.bottom).step_by(size.height as usize) {
                for x in (area.left..area.right).step_by(size.width as usize) {
                    draw(x as f32, y as f32, iw, ih);
                }
            }
            return;
        }
        let (w, h) = if background.style == DWPOS_CENTER {
            (iw, ih)
        } else if background.style == DWPOS_FILL || background.style == DWPOS_SPAN {
            let factor = (aw / iw).max(ah / ih);
            (iw * factor, ih * factor)
        } else if background.style == DWPOS_FIT {
            let factor = (aw / iw).min(ah / ih);
            (iw * factor, ih * factor)
        } else {
            (aw, ah)
        };
        draw(
            area.left as f32 + (aw - w) / 2.,
            area.top as f32 + (ah - h) / 2.,
            w,
            h,
        );
    }
    fn draw(&self, scene: &Scene<'_>) -> windows::core::Result<()> {
        unsafe {
            self.target.BeginDraw();
        }
        self.background(scene.background);
        let hot = scene.hot();
        let drag = scene.input.drag();
        // The expanded selected label belongs in front of neighboring icons.
        let expanded = scene
            .input
            .focus()
            .filter(|id| scene.input.selected().contains(id));
        for visual in scene
            .visuals
            .iter()
            .filter(|v| expanded != Some(v.item.id))
            .chain(scene.visuals.iter().filter(|v| expanded == Some(v.item.id)))
        {
            let id = visual.item.id;
            let selected = scene.input.selected().contains(&id);
            let folder_target =
                drag.is_some_and(|drag| drag.target == Some(id)) && scene.effect != DROPEFFECT_NONE;
            let hot = hot == Some(id);
            self.item(
                visual,
                scene,
                Appearance {
                    selected,
                    hot,
                    folder_target,
                    opacity: if drag.is_some() && selected { 0.45 } else { 1. },
                    ..Default::default()
                },
            );
        }
        if let Some(marquee) = scene.input.marquee() {
            self.fill(marquee, color(0, 120, 215, 48));
            self.border(marquee, color(0, 120, 215, 255));
        }
        if let Some(drag) = drag {
            for placement in &drag.placements {
                if let Some(item) = scene.visuals.iter().find(|v| v.item.id == placement.id) {
                    let delta = Point {
                        x: placement.cell.x - item.item.cell.x,
                        y: placement.cell.y - item.item.cell.y,
                    };
                    let tile = Self::tile(item, scene);
                    self.border(offset(tile, delta), color(190, 222, 246, 145));
                }
            }
            for visual in scene
                .visuals
                .iter()
                .filter(|v| scene.input.selected().contains(&v.item.id))
            {
                self.item(
                    visual,
                    scene,
                    Appearance {
                        opacity: 0.73,
                        shift: drag.delta,
                        ..Default::default()
                    },
                );
            }
            if let Some(point) = scene.pointer {
                self.badge(point, scene);
            }
        }
        unsafe { self.target.EndDraw(None, None) }
    }
    fn tile(visual: &Visual, scene: &Scene<'_>) -> Rect {
        let label = visual.label_bounds(scene.input);
        Rect {
            bottom: label.bottom,
            ..visual.item.icon
        }
    }
    fn item(&self, visual: &Visual, scene: &Scene<'_>, style: Appearance) {
        let tile = offset(Self::tile(visual, scene), style.shift);
        if style.selected || style.hot || style.folder_target {
            let fill = if style.folder_target {
                color(65, 152, 223, 105)
            } else if style.selected && !scene.active {
                color(176, 193, 211, 59)
            } else if style.selected {
                // Translucent desktop selection tint, calibrated against
                // the local native ListView on the same unaltered matte.
                color(149, 195, 231, 102)
            } else {
                color(172, 211, 245, 48)
            };
            self.fill(tile, fill);
            if style.folder_target || (style.hot && !style.selected) {
                self.border(tile, color(174, 213, 247, 128));
            }
        }
        if scene.active && style.opacity == 1. && scene.input.focus() == Some(visual.item.id) {
            self.focus_rect(tile);
        }
        let label = visual.label(scene.input, style.hot);
        let origin = visual.origin;
        let alpha = (style.opacity * 255.) as u8;
        unsafe {
            if let Some(icon) = self.icons.get(&visual.item.id) {
                self.target.DrawBitmap(
                    icon,
                    Some(&rect(offset(visual.icon, style.shift))),
                    style.opacity,
                    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    None,
                );
            }
            let x = (origin.x + style.shift.x) as f32;
            let y = (origin.y + style.shift.y) as f32;
            let shadow = (scene.profile.dpi as f32 / 96.).max(1.);
            self.target
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            if scene.profile.text_shadow {
                for (dx, dy, amount) in [
                    (0., shadow, 112),
                    (-1., shadow, 36),
                    (1., shadow, 42),
                    (0., shadow + 1., 62),
                ] {
                    self.ink
                        .SetColor(&color(0, 0, 0, (amount as f32 * style.opacity) as u8));
                    self.target.DrawTextLayout(
                        Vector2 {
                            X: x + dx,
                            Y: y + dy,
                        },
                        &label.layout,
                        &self.ink,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            let text = scene.profile.text_color.0;
            // GDI on the native opaque desktop uses RGB subpixel coverage.
            // Keep grayscale when the entire ghost is drawn translucently.
            if self.opaque && alpha == 255 {
                self.target
                    .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
            }
            self.ink.SetColor(&color(
                text as u8,
                (text >> 8) as u8,
                (text >> 16) as u8,
                alpha,
            ));
            self.target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &label.layout,
                &self.ink,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        if (style.selected || style.hot) && style.opacity == 1. {
            if let Some(check) = visual.checkbox(scene.profile) {
                self.checkbox(check, style.selected);
            }
        }
    }
    fn focus_rect(&self, r: Rect) {
        let mode = color(177, 152, 131, 220);
        for x in (r.left + 1..r.right - 1).step_by(2) {
            for y in [r.top + 1, r.bottom - 2] {
                self.fill(
                    Rect {
                        left: x,
                        top: y,
                        right: x + 1,
                        bottom: y + 1,
                    },
                    mode,
                );
            }
        }
        for y in (r.top + 1..r.bottom - 1).step_by(2) {
            for x in [r.left + 1, r.right - 2] {
                self.fill(
                    Rect {
                        left: x,
                        top: y,
                        right: x + 1,
                        bottom: y + 1,
                    },
                    mode,
                );
            }
        }
    }
    fn checkbox(&self, r: Rect, checked: bool) {
        self.fill(r, color(252, 252, 252, 255));
        self.border(r, color(52, 52, 52, 255));
        if checked {
            let width = (r.right - r.left) as f32;
            let at = |x: f32, y: f32| Vector2 {
                X: r.left as f32 + x * width,
                Y: r.top as f32 + y * width,
            };
            unsafe {
                self.ink.SetColor(&color(44, 44, 44, 255));
                self.target.DrawLine(
                    at(0.19, 0.52),
                    at(0.41, 0.72),
                    &self.ink,
                    (width * 0.08).max(1.),
                    None,
                );
                self.target.DrawLine(
                    at(0.41, 0.72),
                    at(0.82, 0.27),
                    &self.ink,
                    (width * 0.08).max(1.),
                    None,
                );
            }
        }
    }
    fn badge(&self, point: Point, scene: &Scene<'_>) {
        let target = scene.input.drag().and_then(|drag| drag.target);
        let glyph = if scene.effect.contains(DROPEFFECT_COPY) {
            Some('+')
        } else if scene.effect.contains(DROPEFFECT_LINK) {
            Some('↗')
        } else if target.is_some() && scene.effect == DROPEFFECT_NONE {
            Some('×')
        } else {
            None
        };
        let Some(glyph) = glyph else { return };
        let p = scene.profile;
        let width = p.px(13);
        let r = Rect {
            left: point.x + p.px(12),
            top: point.y + p.px(14),
            right: point.x + p.px(12) + width,
            bottom: point.y + p.px(14) + width,
        };
        self.fill(
            r,
            if glyph == '×' {
                color(130, 42, 42, 255)
            } else {
                color(30, 106, 164, 255)
            },
        );
        self.border(r, color(255, 255, 255, 255));
        let line = |x1: i32, y1: i32, x2: i32, y2: i32| unsafe {
            let v = |x: i32, y: i32| Vector2 {
                X: (r.left + p.px(x)) as f32,
                Y: (r.top + p.px(y)) as f32,
            };
            self.target
                .DrawLine(v(x1, y1), v(x2, y2), &self.ink, p.px(1).max(1) as f32, None);
        };
        match glyph {
            '+' => {
                line(3, 6, 10, 6);
                line(6, 3, 6, 10);
            }
            '↗' => {
                line(3, 9, 9, 3);
                line(5, 3, 10, 3);
                line(9, 3, 9, 8);
            }
            _ => {
                line(3, 3, 10, 10);
                line(10, 3, 3, 10);
            }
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
