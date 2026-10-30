//! D2D/DWrite on a premultiplied DIB for the existing transparent host.
//! Geometry is already physical pixels: keep the target at 96 DPI to avoid
//! scaling hit regions twice. This DC bridge is software, not a GPU claim.
use super::{Surface, color};
use crate::{
    application::{AppResult, ports::IconImage},
    domain::layout::Rect,
};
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
    core::w,
};

#[derive(Clone)]
pub(super) struct Resources {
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
}
impl CanvasCache {
    pub fn begin(&mut self, surface: &Surface, size: f32) -> AppResult<Canvas> {
        let result =
            if let Some((_, resources)) = self.resources.as_ref().filter(|(s, _)| *s == size) {
                let mut canvas = Canvas {
                    resources: resources.clone(),
                    drawing: false,
                };
                canvas.begin(surface).map(|()| canvas)
            } else {
                Canvas::new(surface, size)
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
    }
}
impl std::ops::Deref for Canvas {
    type Target = Resources;
    fn deref(&self) -> &Resources {
        &self.resources
    }
}
impl Canvas {
    pub fn new(surface: &Surface, font_size: f32) -> AppResult<Self> {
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
                w!("Microsoft YaHei UI"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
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
        }
        Ok(())
    }
    pub fn blend_image(
        &mut self,
        image: &IconImage,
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
        let gray;
        let pixels = if grayscale {
            gray = image
                .pixels
                .iter()
                .map(|p| {
                    let g =
                        (((p >> 16) & 255) * 77 + ((p >> 8) & 255) * 150 + (p & 255) * 29) / 256;
                    color(g, g, g, 255) & 0x00ffffff | (p & 0xff000000)
                })
                .collect::<Vec<_>>();
            &gray
        } else {
            &image.pixels
        };
        unsafe {
            let bitmap = self.target.CreateBitmap(
                D2D_SIZE_U {
                    width: image.size,
                    height: image.size,
                },
                Some(pixels.as_ptr().cast()),
                image.size * 4,
                &D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                },
            )?;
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
