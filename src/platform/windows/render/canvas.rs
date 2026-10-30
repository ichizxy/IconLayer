//! D2D/DWrite on a premultiplied DIB for the existing transparent host.
//! Geometry is already physical pixels: keep the target at 96 DPI to avoid
//! scaling hit regions twice. This DC bridge is software, not a GPU claim.
use super::{Surface, color};
use crate::{
    application::{AppResult, ports::IconImage},
    domain::layout::Rect,
};
use std::{cell::RefCell, rc::Rc};
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::*,
            Gdi::HDC,
        },
    },
    core::{PCWSTR, w},
};

#[derive(Clone)]
pub(super) struct Resources {
    bitmaps: Rc<RefCell<super::bitmaps::BitmapCache>>,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    format: IDWriteTextFormat,
    writing: IDWriteFactory,
}
pub(super) struct Canvas {
    resources: Resources,
    drawing: bool,
}
/// Explicitly owned by a live view, never by thread-local storage. Releasing
/// DirectWrite objects from a Windows TLS destructor can hang thread shutdown.
#[derive(Default)]
pub(super) struct CanvasCache {
    resources: Option<(f32, Resources)>,
    font: Option<super::font::Font>,
}
impl CanvasCache {
    pub fn bitmap_metrics(&self) -> super::BitmapMetrics {
        self.resources
            .as_ref()
            .map_or_else(Default::default, |(_, r)| r.bitmaps.borrow().metrics())
    }
    pub fn font_size(&mut self) -> f32 {
        self.font.get_or_insert_with(Default::default).size
    }
    pub fn begin(&mut self, surface: &Surface, size: f32) -> AppResult<Canvas> {
        let result =
            if let Some((_, resources)) = self.resources.as_ref().filter(|(s, _)| *s == size) {
                let mut canvas = Canvas {
                    resources: resources.clone(),
                    drawing: false,
                };
                canvas.begin(surface).map(|()| canvas)
            } else {
                Canvas::new(
                    surface,
                    size,
                    self.font.get_or_insert_with(Default::default),
                )
            };
        match result {
            Ok(canvas) => {
                self.resources = Some((size, canvas.resources.clone()));
                Ok(canvas)
            }
            Err(error) => {
                self.resources = None;
                Err(error)
            }
        }
    }
    pub fn reset(&mut self) {
        self.resources = None;
        self.font = None;
    }
}
impl std::ops::Deref for Canvas {
    type Target = Resources;
    fn deref(&self) -> &Resources {
        &self.resources
    }
}
impl Canvas {
    fn new(surface: &Surface, font_size: f32, font: &super::font::Font) -> AppResult<Self> {
        // SAFETY: factories and target stay on the calling UI thread; the DC
        // remains live through finish. No COM object crosses a worker boundary.
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.,
                dpiY: 96.,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            })?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let writing: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = writing.CreateTextFormat(
                PCWSTR(font.family.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT(font.weight),
                if font.italic {
                    DWRITE_FONT_STYLE_ITALIC
                } else {
                    DWRITE_FONT_STYLE_NORMAL
                },
                DWRITE_FONT_STRETCH_NORMAL,
                font_size,
                w!("zh-CN"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let ellipsis = writing.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                },
                &ellipsis,
            )?;
            let brush = target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let mut canvas = Self {
                resources: Resources {
                    bitmaps: Rc::new(RefCell::new(Default::default())),
                    target,
                    brush,
                    format,
                    writing,
                },
                drawing: false,
            };
            canvas.begin(surface)?;
            Ok(canvas)
        }
    }
    fn begin(&mut self, surface: &Surface) -> AppResult<()> {
        self.bitmaps.borrow_mut().retire_unowned();
        unsafe {
            self.target.BindDC(
                HDC(surface.dc),
                &RECT {
                    left: 0,
                    top: 0,
                    right: surface.width,
                    bottom: surface.height,
                },
            )?;
            self.target.BeginDraw();
            self.target.Clear(Some(&D2D1_COLOR_F::default()));
        }
        self.drawing = true;
        Ok(())
    }
    pub fn finish(&mut self) -> AppResult<()> {
        self.drawing = false;
        unsafe {
            self.target.EndDraw(None, None)?;
        }
        Ok(())
    }
    pub fn clip(&self, r: Rect) {
        unsafe {
            self.target
                .PushAxisAlignedClip(&rect(r), D2D1_ANTIALIAS_MODE_ALIASED);
        }
    }
    pub fn unclip(&self) {
        unsafe {
            self.target.PopAxisAlignedClip();
        }
    }
    fn ink(&self, pixel: u32) {
        let a = pixel >> 24;
        let divisor = a.max(1) as f32;
        unsafe {
            self.brush.SetColor(&D2D1_COLOR_F {
                r: ((pixel >> 16) & 255) as f32 / divisor,
                g: ((pixel >> 8) & 255) as f32 / divisor,
                b: (pixel & 255) as f32 / divisor,
                a: a as f32 / 255.,
            });
        }
    }
    pub fn fill(&mut self, r: Rect, pixel: u32) {
        if r.width <= 0 || r.height <= 0 {
            return;
        }
        self.ink(pixel);
        unsafe {
            self.target.FillRectangle(&rect(r), &self.brush);
        }
    }
    pub fn label(&self, value: &str, r: Rect, pixel: u32) -> AppResult<()> {
        self.text(value, r, pixel, false, false)
    }
    pub fn item_label(&self, value: &str, r: Rect, pixel: u32, grid: bool) -> AppResult<()> {
        self.text(value, r, pixel, grid, true)
    }
    fn text(&self, value: &str, r: Rect, pixel: u32, grid: bool, shadow: bool) -> AppResult<()> {
        if r.width <= 0 || r.height <= 0 || value.is_empty() {
            return Ok(());
        }
        let text: Vec<u16> = value.encode_utf16().collect();
        unsafe {
            let layout = self.writing.CreateTextLayout(
                &text,
                &self.format,
                r.width as f32,
                r.height as f32,
            )?;
            if grid {
                layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
                let line = self.format.GetFontSize() * 1.15;
                layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, line * 0.8)?;
                // Two complete lines at most; oversized system fonts fall back
                // to one clipped line rather than painting outside hit bounds.
                layout.SetMaxHeight((line * 2.).min(r.height as f32))?;
            }
            self.clip(r);
            if shadow {
                let luminance =
                    ((pixel >> 16) & 255) * 77 + ((pixel >> 8) & 255) * 150 + (pixel & 255) * 29;
                let shade = if luminance > 128 * 256 { 0 } else { 255 };
                self.ink(color(shade, shade, shade, 170));
                let offset = (self.format.GetFontSize() / 12.).round().max(1.);
                self.target.DrawTextLayout(
                    windows_numerics::Vector2 {
                        X: r.x as f32 + offset,
                        Y: r.y as f32 + offset,
                    },
                    &layout,
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            self.ink(pixel);
            self.target.DrawTextLayout(
                windows_numerics::Vector2 {
                    X: r.x as f32,
                    Y: r.y as f32,
                },
                &layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            self.unclip();
        }
        Ok(())
    }
    pub fn blend_image(
        &mut self,
        image: &Rc<IconImage>,
        r: Rect,
        clip: Rect,
        grayscale: bool,
    ) -> AppResult<()> {
        if image.size == 0
            || (image.size as usize).checked_mul(image.size as usize) != Some(image.pixels.len())
            || r.width <= 0
            || r.height <= 0
        {
            return Ok(());
        }
        let bitmap = self
            .bitmaps
            .borrow_mut()
            .get(&self.target, image, grayscale)?;
        unsafe {
            self.clip(clip);
            self.target.DrawBitmap(
                &bitmap,
                Some(&rect(r)),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            self.unclip();
        }
        Ok(())
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        if self.drawing {
            unsafe {
                let _ = self.target.EndDraw(None, None);
            }
        }
    }
}

fn rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x as f32,
        top: r.y as f32,
        right: (r.x + r.width) as f32,
        bottom: (r.y + r.height) as f32,
    }
}

#[cfg(test)]
mod checks {
    use super::*;
    fn draw_icon(cache: &mut CanvasCache, image: &Rc<IconImage>, gray: bool, size: f32) -> u32 {
        let mut surface = Surface::new(16, 16).unwrap();
        let mut canvas = cache.begin(&surface, size).unwrap();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 16,
            height: 16,
        };
        canvas.blend_image(image, rect, rect, gray).unwrap();
        canvas.finish().unwrap();
        surface.pixels()[8 * 16 + 8]
    }
    #[test]
    fn bitmap_uploads_are_reused_but_gray_replacement_and_new_target_are_distinct() {
        let red = Rc::new(IconImage {
            size: 2,
            pixels: vec![0xffff0000; 4],
        });
        let blue = Rc::new(IconImage {
            size: 2,
            pixels: vec![0xff0000ff; 4],
        });
        let mut cache = CanvasCache::default();
        for _ in 0..20 {
            assert_eq!(draw_icon(&mut cache, &red, false, 12.), 0xffff0000);
        }
        {
            let bitmaps = cache.resources.as_ref().unwrap().1.bitmaps.borrow();
            assert_eq!((bitmaps.uploads, bitmaps.hits), (1, 19));
        }
        let gray = draw_icon(&mut cache, &red, true, 12.);
        assert_eq!((gray >> 16) & 255, gray & 255);
        assert_eq!((gray >> 8) & 255, gray & 255);
        assert_eq!(gray >> 24, 255);
        assert_eq!(draw_icon(&mut cache, &blue, false, 12.), 0xff0000ff);
        assert_eq!(
            cache.resources.as_ref().unwrap().1.bitmaps.borrow().uploads,
            3
        );
        assert_eq!(draw_icon(&mut cache, &blue, false, 18.), 0xff0000ff);
        assert_eq!(
            cache.resources.as_ref().unwrap().1.bitmaps.borrow().uploads,
            1
        );
        cache.reset();
        assert_eq!(draw_icon(&mut cache, &red, false, 12.), 0xffff0000);
        assert_eq!(
            cache.resources.as_ref().unwrap().1.bitmaps.borrow().uploads,
            1
        );
    }
    #[test]
    fn bitmap_budget_evicts_lru_and_never_pins_oversized_sources() {
        let surface = Surface::new(16, 16).unwrap();
        let mut cache = CanvasCache::default();
        let mut canvas = cache.begin(&surface, 12.).unwrap();
        let mut textures = super::super::bitmaps::BitmapCache::new(64);
        let images: Vec<_> = (0..3)
            .map(|i| {
                Rc::new(IconImage {
                    size: 2,
                    pixels: vec![0xff000000 | i; 4],
                })
            })
            .collect();
        for i in [0, 1, 0, 2] {
            textures.get(&canvas.target, &images[i], false).unwrap();
        }
        assert_eq!(textures.usage(), (2, 64));
        assert_eq!((textures.uploads, textures.hits), (3, 1));
        textures.get(&canvas.target, &images[1], false).unwrap();
        assert_eq!(textures.uploads, 4);
        let huge = Rc::new(IconImage {
            size: 4,
            pixels: vec![0xffffffff; 16],
        });
        textures.get(&canvas.target, &huge, false).unwrap();
        assert_eq!(textures.usage(), (2, 64));
        assert_eq!(Rc::strong_count(&huge), 1);
        drop(images);
        textures.retire_unowned();
        assert_eq!(textures.usage(), (0, 0));
        canvas.finish().unwrap();
    }
    #[test]
    fn paired_gray_cache_releases_retired_sources_and_prevents_in_place_pixel_edits() {
        let mut source = Rc::new(IconImage {
            size: 2,
            pixels: vec![0x80400000; 4],
        });
        let mut cache = CanvasCache::default();
        draw_icon(&mut cache, &source, false, 12.);
        draw_icon(&mut cache, &source, true, 12.);
        assert!(Rc::get_mut(&mut source).is_none());
        drop(source);
        let surface = Surface::new(16, 16).unwrap();
        let mut canvas = cache.begin(&surface, 12.).unwrap();
        assert_eq!(canvas.bitmaps.borrow().usage(), (0, 0));
        canvas.finish().unwrap();
    }
    #[test]
    fn cached_format_uses_the_system_font_and_can_be_invalidated() {
        let font = super::super::font::Font::default();
        let surface = Surface::new(100, 60).unwrap();
        let mut cache = CanvasCache::default();
        assert_eq!(cache.font_size(), font.size);
        let mut canvas = cache.begin(&surface, font.size * 1.5).unwrap();
        unsafe {
            let mut family = vec![0; canvas.format.GetFontFamilyNameLength() as usize + 1];
            canvas.format.GetFontFamilyName(&mut family).unwrap();
            assert_eq!(family, font.family);
            assert_eq!(canvas.format.GetFontSize(), font.size * 1.5);
            assert_eq!(canvas.format.GetFontWeight().0, font.weight);
        }
        canvas.finish().unwrap();
        drop(canvas);
        cache.reset();
        assert!(cache.resources.is_none() && cache.font.is_none());
        assert_eq!(cache.font_size(), font.size);
    }
}
