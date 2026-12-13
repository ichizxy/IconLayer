//! DirectWrite projects the shared hit geometry; Direct2D paints a resolved frame.
use crate::{
    Result,
    desktop::{Background, Profile, Raster},
    input::{DragPreview, Item, Point, Rect},
    window::organization::{Geometry, PlacementPreview},
};
use std::collections::{BTreeMap, BTreeSet};
use windows::{
    Win32::{
        Foundation::{D2DERR_RECREATE_TARGET, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
        UI::Shell::{DWPOS_CENTER, DWPOS_FILL, DWPOS_FIT, DWPOS_SPAN, DWPOS_TILE},
    },
    core::{Interface, PCWSTR, w},
};
use windows_numerics::Vector2;

#[path = "render/dock.rs"]
mod dock;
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
#[derive(Clone)]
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

    pub(crate) fn panel_title(
        &self,
        title: &str,
        width: i32,
        profile: &Profile,
    ) -> Result<IDWriteTextLayout> {
        let units: Vec<_> = title.encode_utf16().collect();
        unsafe {
            let layout = self.factory.CreateTextLayout(
                &units,
                &self.format,
                width as f32,
                profile.px(36) as f32,
            )?;
            let all = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: units.len() as u32,
            };
            layout.SetFontSize(profile.px(14) as f32, all)?;
            layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, all)?;
            layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            layout.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &self.ellipsis,
            )?;
            Ok(layout)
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

#[derive(Clone)]
pub(crate) struct Visual {
    pub item: Item,
    pub icon: Rect,
    normal: Label,
    expanded: Label,
    underlined: Option<Label>,
    origin: Point,
    label_bounds: Rect,
    expanded_bounds: Rect,
    reveal: bool,
    expanded_width: i32,
    expanded_origin: Point,
    pub checkbox: Option<Rect>,
}
impl Visual {
    pub fn icon_rect(cell: Point, profile: &Profile) -> Rect {
        let left = cell.x + profile.inset.x;
        let top = cell.y + profile.inset.y;
        Rect {
            left,
            top,
            right: left + profile.icon,
            bottom: top + profile.icon,
        }
    }

    pub fn new(
        id: usize,
        name: &str,
        folder: bool,
        cell: Point,
        profile: &Profile,
        text: &Text,
    ) -> Result<Self> {
        let icon = Self::icon_rect(cell, profile);
        let width = (profile.grid.step.x - profile.px(4)).max(1);
        let label_x = cell.x + (profile.grid.step.x - width) / 2;
        let label_y = icon.bottom + profile.px(2);
        let normal = text.label(name, width, 2, false)?;
        let work = profile.grid.bounds;
        let mut expanded_width = width;
        let mut expanded = normal.clone();
        let reveal = normal.clipped;
        if reveal {
            // Keep the icon still and give only the selected name more room.
            let available = (work.right - work.left - 2 * profile.px(4)).max(1);
            expanded_width = width.min(available);
            let lines = ((work.bottom - work.top - 2 * profile.px(4)) / text.line).max(1);
            loop {
                expanded = text.label(name, expanded_width, lines, false)?;
                if !expanded.clipped || expanded_width == available {
                    break;
                }
                expanded_width = (2 * expanded_width).min(available);
            }
        }
        let underlined = profile
            .limits
            .single_click
            .then(|| text.label(name, width, 2, true))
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
        let label_bounds = Self::bounds(&normal, width, origin, label_pad, label_max);
        let show_plate = reveal || label_bounds.intersection(work) != Some(label_bounds);
        let (expanded_origin, expanded_bounds) = if show_plate {
            Self::full_bounds(icon, profile, &expanded, expanded_width)
        } else {
            (origin, label_bounds)
        };
        let checkbox = profile.checkboxes.then(|| {
            let edge = profile.px(13).min(profile.icon);
            Rect {
                right: icon.left + edge,
                bottom: icon.top + edge,
                ..icon
            }
        });
        Ok(Self {
            item: Item {
                id,
                image: icon,
                icon: icon_hit,
                label: Self::hit_label(label_bounds, icon_hit),
                expanded_label: if show_plate {
                    expanded_bounds
                } else {
                    Self::hit_label(label_bounds, icon_hit)
                },
                label_ink: label_bounds,
                expanded_label_ink: expanded_bounds,
                cell,
                folder,
            },
            icon,
            normal,
            expanded,
            underlined,
            origin,
            label_bounds,
            expanded_bounds,
            reveal,
            expanded_width,
            expanded_origin,
            checkbox,
        })
    }
    pub fn relocated(&self, cell: Point, profile: &Profile) -> Result<Self> {
        let shift = Point {
            x: cell.x - self.item.cell.x,
            y: cell.y - self.item.cell.y,
        };
        let mut moved = self.clone();
        moved.item.cell = cell;
        moved.icon = self.icon.translated(shift);
        moved.item.image = moved.icon;
        moved.item.icon = self.item.icon.translated(shift);
        moved.checkbox = self.checkbox.map(|check| check.translated(shift));
        moved.origin = Point {
            x: self.origin.x + shift.x,
            y: self.origin.y + shift.y,
        };
        moved.label_bounds = self.label_bounds.translated(shift);
        moved.item.label = self.item.label.translated(shift);
        moved.item.label_ink = moved.label_bounds;
        if self.reveal
            || moved.label_bounds.intersection(profile.grid.bounds) != Some(moved.label_bounds)
        {
            (moved.expanded_origin, moved.expanded_bounds) =
                Self::full_bounds(moved.icon, profile, &moved.expanded, self.expanded_width);
            moved.item.expanded_label = moved.expanded_bounds;
        } else {
            moved.expanded_origin = moved.origin;
            moved.expanded_bounds = moved.label_bounds;
            moved.item.expanded_label = moved.item.label;
        }
        moved.item.expanded_label_ink = moved.expanded_bounds;
        Ok(moved)
    }


    fn full_bounds(icon: Rect, p: &Profile, label: &Label, width: i32) -> (Point, Rect) {
        let pad = p.px(1);
        let work = p.grid.bounds;
        let w = (label.width + 2 * pad).min(work.right - work.left);
        let h = (label.height + pad).min(work.bottom - work.top);
        let x = ((icon.left + icon.right - w) / 2).clamp(work.left, work.right - w);
        let below = icon.bottom + p.px(2);
        let y = (if below + h <= work.bottom {
            below
        } else {
            icon.top - p.px(1) - h
        })
        .clamp(work.top, work.bottom - h);
        (
            Point {
                x: x + (w - width) / 2,
                y,
            },
            Rect {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
        )
    }
    fn hit_label(label: Rect, icon: Rect) -> Rect {
        // The physical pixel between visible rectangles is label territory.
        Rect {
            top: label.top.min(icon.bottom),
            ..label
        }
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
    pub fn label_bounds(&self, expanded: Option<usize>) -> Rect {
        if expanded == Some(self.item.id) {
            self.expanded_bounds
        } else {
            self.label_bounds
        }
    }
    pub fn lines(&self, expanded: Option<usize>) -> u32 {
        self.label(expanded, false).lines
    }
    fn label(&self, expanded: Option<usize>, hot: bool) -> &Label {
        if expanded == Some(self.item.id) {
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
    pub fn retain_icons(&mut self, current: &BTreeSet<usize>) {
        if let Some(device) = &mut self.device {
            device.icons.retain(|id, _| current.contains(id));
        }
    }
    pub fn remove_icon(&mut self,id:usize) {if let Some(d)=&mut self.device {d.icons.remove(&id);} }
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

    #[cfg(test)]
    pub(crate) fn presented_icon(&self, rect: Rect) -> Vec<u32> {
        self.layered.as_ref().unwrap().pixels(rect)
    }

    #[cfg(test)]
    pub(crate) fn presented_rgba(&self, rect: Rect) -> Result<Vec<u8>> {
        self.layered
            .as_ref()
            .ok_or("没有已提交的分层帧")?
            .premultiplied_rgba(rect)
    }
    pub fn draw<'a>(
        &mut self,
        window: HWND,
        scene: &Scene<'_>,
        live: bool,
        images: impl Iterator<Item = (usize, &'a Raster)>,
    ) -> Result<()> {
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
            self.device = Some(Device::new(target, scene.background, !live, images)?);
        }
        let device = self.device.as_ref().unwrap();
        if let Some(layered) = &self.layered {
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
    pub visitors: &'a [crate::window::cross_screen::Ghost],
    pub content_visible: bool,
    pub profile: &'a Profile,
    pub background: &'a Background,
    pub visuals: &'a [Visual],
    pub pointer: Option<Point>,
    pub active: bool,
    pub selected: &'a BTreeSet<usize>,
    pub focus: Option<usize>,
    pub expanded: Option<usize>,
    pub hot: Option<usize>,
    pub box_hot: Option<&'a (organizer::BoxId, organizer::TileKey)>,
    pub editing_label: Option<usize>,
    pub hidden_labels: &'a BTreeSet<usize>,
    pub marquee: Option<(Rect, bool)>,
    pub drag: Option<&'a DragPreview>,
    pub pointer_image: Option<(Point, &'a [usize])>,
    pub folder_highlight: Option<usize>,
    pub drop_badge: Option<DropBadge>,
    pub organizer: &'a Geometry,
    pub docks: &'a [crate::window::dock::Frame<'a>],
    pub dock_target: Option<organizer::BoxId>,
    pub box_preview: Option<Rect>,
    pub placement_preview: Option<&'a PlacementPreview>,
    pub box_target: Option<organizer::BoxId>,
}

#[derive(Clone, Copy)]
pub(crate) enum DropBadge {
    Copy,
    Link,
    Blocked,
}

impl Device {
    fn new<'a>(
        target: ID2D1RenderTarget,
        background: &Background,
        opaque: bool,
        images: impl Iterator<Item = (usize, &'a Raster)>,
    ) -> Result<Self> {
        unsafe {
            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let ink = target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let wallpaper = background
                .image
                .as_ref()
                .map(|image| Self::upload(&target, image))
                .transpose()?;
            let icons = images
                .map(|(id, image)| Ok((id, Self::upload(&target, image)?)))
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
        if !scene.content_visible {
            return unsafe { self.target.EndDraw(None, None) };
        }
        let drag = scene.drag;
        // Desktop -> box fills/chrome -> box content -> transient gestures
        // -> Dock. Expanded labels rise within their own item layer only.
        self.draw_items(scene, false);
        if let Some(guide) = scene.placement_preview.and_then(|p| p.pointer_drag?.guide) {
            self.border(guide, color(190, 222, 246, 130));
        }
        self.organizer(scene);
        self.draw_box_decorations(scene);
        self.draw_items(scene, true);
        // Lift only the label, never the icon or its stack position.
        if let Some(id) = scene.expanded
            && scene.drag.is_none() && scene.pointer_image.is_none()
        {
            let visual = scene.visuals.iter().find(|v| v.item.id == id).or_else(||
                scene.organizer.panels.iter().flat_map(|p| &p.decorations)
                    .find(|d| d.instance == Some(id)).and_then(|d| d.visual.as_ref()));
            if let Some(v) = visual {
                let label = v.expanded_bounds;
                let icon = v.item.icon;
                let clip = Rect {
                    left: label.left.min(icon.left), right: label.right.max(icon.right),
                    top: if label.top >= icon.bottom { icon.bottom } else { label.top },
                    bottom: if label.bottom <= icon.top { icon.top } else { label.bottom },
                };
                unsafe { self.target.PushAxisAlignedClip(&rect(clip), D2D1_ANTIALIAS_MODE_ALIASED); }
                self.paint_item(v, scene, Appearance { expanded: true, selected: true,
                    hide_label: scene.editing_label == Some(id), opacity: 1., ..Default::default() });
                unsafe { self.target.PopAxisAlignedClip(); }
            }
        }
        if let Some((marquee, fill)) = scene.marquee {
            if fill {
                self.fill(marquee, color(0, 120, 215, 48));
            }
            self.border(marquee, color(0, 120, 215, 255));
        }
        self.draw_box_controls(scene);
        if let Some(drag) = drag {
            let inserting = scene
                .placement_preview
                .is_some_and(|preview| preview.over_box || !preview.dragged_ids.is_empty());
            for placement in drag
                .placements
                .iter()
                .filter(|_| scene.placement_preview.is_none())
            {
                if let Some(item) = scene.visuals.iter().find(|v| v.item.id == placement.id) {
                    let delta = Point {
                        x: placement.cell.x - item.item.cell.x,
                        y: placement.cell.y - item.item.cell.y,
                    };
                    let tile = Self::tile(item, scene);
                    self.border(tile.translated(delta), color(190, 222, 246, 145));
                }
            }
            for visual in scene
                .visuals
                .iter()
                .filter(|v| !inserting && scene.selected.contains(&v.item.id))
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
        }
        if let Some((delta, ids)) = scene.pointer_image {
            // Bottom-to-top order is captured from the source, not the order
            // in which members (or their future seats) happen to be enumerated.
            for id in ids {
                if let Some(visual) = scene.visuals.iter().find(|v| v.item.id == *id) {
                    // A floating name must not overprint the item underneath.
                    // Leave resting labels alone; show the moving name in clear space.
                    let label = visual.label_bounds(scene.expanded).translated(delta);
                    let covered = scene.visuals.iter().any(|other| {
                        (scene.organizer.boxed(other.item.id)
                            || !scene.hidden_labels.contains(&other.item.id))
                            && label
                                .intersection(other.label_bounds(scene.expanded))
                                .is_some()
                    });
                    self.item(
                        visual,
                        scene,
                        Appearance {
                            opacity: 0.73,
                            shift: delta,
                            hide_label: covered || scene.hidden_labels.contains(id),
                            ..Default::default()
                        },
                    );
                }
            }
        }
        if let Some(slot) = scene
            .placement_preview
            .and_then(|preview| preview.box_insertion.as_ref())
        {
            let r = slot.rect;
            self.fill(
                Rect {
                    left: r.left - 1,
                    top: r.top - 1,
                    right: r.right + 1,
                    bottom: r.bottom + 1,
                },
                color(18, 35, 49, 245),
            );
            self.fill(r, color(112, 190, 255, 255));
        }
        self.draw_docks(scene);
        for ghost in scene.visitors {
            if let Some(image) = self.icons.get(&ghost.key) {
                unsafe { self.target.DrawBitmap(image,Some(&rect(ghost.rect)),0.72,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,None); }
            }
        }
        if let Some((point, badge)) = scene.pointer.zip(scene.drop_badge) {
            self.badge(point, badge, scene.profile);
        }
        if let Some(r) = scene.box_preview {
            self.border(r, color(112, 190, 255, 255));
        }
        unsafe { self.target.EndDraw(None, None) }
    }
    fn draw_items(&self, scene: &Scene<'_>, boxed: bool) {
        let expanded = scene.expanded;
        let mut layer: Vec<_> = scene
            .visuals
            .iter()
            .filter(|v| scene.organizer.boxed(v.item.id) == boxed)
            .collect();
        if !boxed && !scene.organizer.layers.desktop_stack.is_empty() {
            layer.sort_by_key(|v| {
                scene
                    .organizer
                    .layers
                    .desktop_stack
                    .get(&v.item.id)
                    .copied()
                    .unwrap_or(0)
            });
        } else {
            layer.sort_by_key(|v| expanded == Some(v.item.id));
        }
        for visual in layer {
            let id = visual.item.id;
            let selected = scene.selected.contains(&id);
            let source = scene
                .pointer_image
                .is_some_and(|(_, ids)| ids.contains(&id));
            self.item(
                visual,
                scene,
                Appearance {
                    selected: selected && !source,
                    hot: scene.hot == Some(id) && !source,
                    folder_target: scene.folder_highlight == Some(id),
                    expanded: expanded == Some(id) && scene.drag.is_none() && scene.pointer_image.is_none(),
                    hide_label: scene.editing_label == Some(id) || !boxed && scene.hidden_labels.contains(&id) && expanded != Some(id),
                    opacity: if source || (scene.drag.is_some() && selected) {
                        0.45
                    } else {
                        1.
                    },
                    ..Default::default()
                },
            );
        }
    }
    fn organizer(&self, scene: &Scene<'_>) {
        let p = scene.profile;
        let ink = color(245, 246, 248, 255);
        let stroke = color(255, 255, 255, 65);
        let accent = color(125, 195, 255, 255);
        let dot = p.px(1).max(1);
        for panel in &scene.organizer.panels {
            let active = scene.box_target == Some(panel.id);
            let alpha = match panel.background {
                organizer::BoxBackground::Opaque => 255,
                organizer::BoxBackground::Translucent => 144,
                organizer::BoxBackground::Transparent => 0,
            };
            let shape = D2D1_ROUNDED_RECT {
                rect: rect(panel.rect),
                radiusX: p.px(8) as f32,
                radiusY: p.px(8) as f32,
            };
            unsafe {
                if alpha != 0 {
                    self.ink.SetColor(&color(32, 34, 38, alpha));
                    self.target.FillRoundedRectangle(&shape, &self.ink);
                }
                self.target
                    .PushAxisAlignedClip(&rect(panel.header), D2D1_ANTIALIAS_MODE_ALIASED);
                self.ink.SetColor(&color(32, 34, 38, 255));
                self.target.FillRoundedRectangle(&shape, &self.ink);
                self.target.PopAxisAlignedClip();
                self.ink.SetColor(&color(13, 16, 22, 162));
                self.target
                    .DrawRoundedRectangle(&shape, &self.ink, 2., None);
                self.ink.SetColor(&if active { accent } else { stroke });
                self.target
                    .DrawRoundedRectangle(&shape, &self.ink, 1., None);
            }
            self.fill(
                Rect {
                    left: panel.header.left + p.px(1),
                    right: panel.header.right - p.px(1),
                    top: panel.header.bottom - dot,
                    bottom: panel.header.bottom,
                },
                if active { accent } else { stroke },
            );
            if scene.pointer.is_some_and(|at| panel.menu.contains(at)) {
                self.fill(
                    Rect {
                        left: panel.menu.left + p.px(3),
                        right: panel.menu.right - p.px(3),
                        top: panel.menu.top + p.px(4),
                        bottom: panel.menu.bottom - p.px(4),
                    },
                    color(255, 255, 255, 30),
                );
            }
            unsafe {
                self.ink.SetColor(&ink);
                self.target.DrawTextLayout(
                    Vector2 {
                        X: (panel.header.left + p.px(8)) as f32,
                        Y: panel.header.top as f32,
                    },
                    &panel.title,
                    &self.ink,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            let cx = (panel.menu.left + panel.menu.right) / 2;
            let cy = (panel.menu.top + panel.menu.bottom) / 2;
            for offset in [-5, 0, 5] {
                let x = cx + p.px(offset);
                self.fill(
                    Rect {
                        left: x,
                        top: cy,
                        right: x + p.px(2),
                        bottom: cy + p.px(2),
                    },
                    ink,
                );
            }
        }
    }

    fn draw_box_controls(&self, scene: &Scene<'_>) {
        let p = scene.profile;
        let accent = color(125, 195, 255, 255);
        for panel in &scene.organizer.panels {
            let lines = if scene.pointer.is_some_and(|at| panel.resize.contains(at)) {
                accent
            } else {
                color(216, 223, 231, 180)
            };
            for offset in [5, 9] {
                let from = Vector2 {
                    X: (panel.rect.right - p.px(offset + 4)) as f32,
                    Y: (panel.rect.bottom - p.px(4)) as f32,
                };
                let to = Vector2 {
                    X: (panel.rect.right - p.px(4)) as f32,
                    Y: (panel.rect.bottom - p.px(offset + 4)) as f32,
                };
                unsafe {
                    self.ink.SetColor(&color(13, 16, 22, 220));
                    self.target.DrawLine(from, to, &self.ink, 2.5, None);
                    self.ink.SetColor(&lines);
                    self.target.DrawLine(from, to, &self.ink, 1., None);
                }
            }
        }
        if let (Some(button), Some(label)) = (
            scene.organizer.overflow_control,
            &scene.organizer.overflow_label,
        ) {
            let hot = scene.pointer.is_some_and(|at| button.contains(at));
            let outline = D2D1_ROUNDED_RECT {
                rect: rect(button),
                radiusX: p.px(8) as f32,
                radiusY: p.px(8) as f32,
            };
            unsafe {
                self.ink.SetColor(&if hot {
                    color(55, 60, 70, 255)
                } else {
                    color(32, 34, 38, 246)
                });
                self.target.FillRoundedRectangle(&outline, &self.ink);
                self.ink.SetColor(&color(255, 255, 255, 65));
                self.target
                    .DrawRoundedRectangle(&outline, &self.ink, 1., None);
                self.ink.SetColor(&accent);
                self.target.DrawTextLayout(
                    Vector2 {
                        X: (button.left + p.px(8)) as f32,
                        Y: button.top as f32,
                    },
                    label,
                    &self.ink,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }
    fn tile(visual: &Visual, _scene: &Scene<'_>) -> Rect {
        let label = visual.label_bounds(None);
        Rect {
            bottom: label.bottom,
            ..visual.item.icon
        }
    }
    fn item(&self, visual: &Visual, scene: &Scene<'_>, style: Appearance) {
        if style.expanded {
            unsafe { self.target.PushAxisAlignedClip(&rect(visual.item.icon), D2D1_ANTIALIAS_MODE_ALIASED); }
            self.paint_item(visual, scene, style);
            unsafe { self.target.PopAxisAlignedClip(); }
        } else {
            self.paint_item(visual, scene, style);
        }
    }
    fn paint_item(&self, visual: &Visual, scene: &Scene<'_>, style: Appearance) {
        let tile = if style.expanded {
            let name = visual.expanded_bounds;
            let icon = visual.item.icon;
            Rect { left: icon.left.min(name.left), top: icon.top.min(name.top), right: icon.right.max(name.right), bottom: icon.bottom.max(name.bottom) }
        } else if style.hide_label {
            visual.item.icon
        } else {
            Self::tile(visual, scene)
        }
        .translated(style.shift);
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
        if scene.active && style.opacity == 1. && scene.focus == Some(visual.item.id) {
            self.focus_rect(tile);
        }
        let label = visual.label(style.expanded.then_some(visual.item.id), style.hot);
        let origin = if style.expanded { visual.expanded_origin } else { visual.origin };
        let alpha = (style.opacity * 255.) as u8;
        unsafe {
            if let Some(icon) = self.icons.get(&visual.item.id) {
                self.target.DrawBitmap(
                    icon,
                    Some(&rect(visual.icon.translated(style.shift))),
                    style.opacity,
                    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    None,
                );
            }
            if !style.hide_label {
                let x = (origin.x + style.shift.x) as f32;
                let y = (origin.y + style.shift.y) as f32;
                let shadow = (scene.profile.dpi as f32 / 96.).max(1.);
                self.target
                    .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                if scene.profile.text_shadow || scene.organizer.boxed(visual.item.id) {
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
        }
        if (style.selected || style.hot)
            && style.opacity == 1.
            && let Some(check) = visual.checkbox
        {
            self.checkbox(check, style.selected);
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
    fn badge(&self, point: Point, badge: DropBadge, p: &Profile) {
        let width = p.px(13);
        let r = Rect {
            left: point.x + p.px(12),
            top: point.y + p.px(14),
            right: point.x + p.px(12) + width,
            bottom: point.y + p.px(14) + width,
        };
        self.fill(
            r,
            if matches!(badge, DropBadge::Blocked) {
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
        match badge {
            DropBadge::Copy => {
                line(3, 6, 10, 6);
                line(6, 3, 6, 10);
            }
            DropBadge::Link => {
                line(3, 9, 9, 3);
                line(5, 3, 10, 3);
                line(9, 3, 9, 8);
            }
            DropBadge::Blocked => {
                line(3, 3, 10, 10);
                line(10, 3, 3, 10);
            }
        }
    }
}

#[derive(Default)]
struct Appearance {
    expanded: bool,
    hide_label: bool,
    selected: bool,
    hot: bool,
    folder_target: bool,
    opacity: f32,
    shift: Point,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Grid, Limits};
    use windows::Win32::{Foundation::COLORREF, Graphics::Gdi::LOGFONTW};

    #[test]
    fn relocation_keeps_complete_text_visible_at_workspace_edges() -> Result<()> {
        let profile = Profile {
            dpi: 144,
            icon: 74,
            inset: Point { x: 20, y: 5 },
            grid: Grid {
                bounds: Rect {
                    left: 0,
                    top: 0,
                    right: 230,
                    bottom: 905,
                },
                origin: Point { x: 0, y: 2 },
                step: Point { x: 115, y: 150 },
            },
            limits: Limits {
                double_ms: 500,
                double_width: 4,
                double_height: 4,
                drag_width: 4,
                drag_height: 4,
                single_click: true,
            },
            font: LOGFONTW::default(),
            text_color: COLORREF(0x00ff_ffff),
            text_shadow: true,
            checkboxes: true,
        };
        let text = Text::new(&profile)?;
        let name = "超长的桌面标签需要在靠近工作区底边时重新计算展开的行数".repeat(3) + ".txt";
        let top = Visual::new(1, &name, false, profile.grid.origin, &profile, &text)?;
        let across = top.relocated(Point { x: 115, y: 2 }, &profile)?;
        assert_eq!(
            across.expanded.layout.as_raw(),
            top.expanded.layout.as_raw()
        );
        let corner = Point { x: 115, y: 752 };
        let near_edge = across.relocated(corner, &profile)?;
        let fresh = Visual::new(1, &name, false, corner, &profile, &text)?;
        assert_eq!(near_edge.normal.layout.as_raw(), top.normal.layout.as_raw());
        assert_eq!(
            near_edge.underlined.as_ref().unwrap().layout.as_raw(),
            top.underlined.as_ref().unwrap().layout.as_raw(),
        );
        let short = Visual::new(
            2,
            "Note.txt",
            false,
            profile.grid.origin,
            &profile,
            &text,
        )?;
        let bottom = short.relocated(
            Point {
                x: 100,
                y: profile.grid.bounds.bottom - profile.icon,
            },
            &profile,
        )?;
        assert_eq!(short.label_bounds, short.expanded_bounds);
        assert_ne!(bottom.label_bounds, bottom.expanded_bounds);
        assert_eq!(
            bottom.expanded_bounds.intersection(profile.grid.bounds),
            Some(bottom.expanded_bounds)
        );
        assert!(!near_edge.expanded.clipped);
        assert_eq!(near_edge.lines(Some(1)), top.lines(Some(1)));
        assert!(near_edge.expanded_bounds.bottom <= profile.grid.bounds.bottom);
        assert_eq!(near_edge.icon, fresh.icon);
        assert_eq!(near_edge.checkbox, fresh.checkbox);
        for expanded in [None, Some(1)] {
            assert_eq!(
                near_edge.label_bounds(expanded),
                fresh.label_bounds(expanded)
            );
            assert_eq!(
                near_edge.item.label_at(expanded),
                fresh.item.label_at(expanded)
            );
            assert_eq!(near_edge.lines(expanded), fresh.lines(expanded));
        }
        Ok(())
    }
}
