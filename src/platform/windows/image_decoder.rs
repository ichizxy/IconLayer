//! WIC objects never cross a thread. All COM interfaces are dropped before the
//! apartment and all memory streams before their input buffer goes out of scope.
use crate::application::{
    AppResult,
    images::{ImageDecoder, MAX_EDGE, RasterImage, SOURCE_LIMIT},
};
use windows::Win32::{Graphics::Imaging::*, System::Com::*};
pub struct WicDecoder;
#[cfg(test)]
mod checks;
impl ImageDecoder for WicDecoder {
    fn decode(&self, bytes: &[u8]) -> AppResult<RasterImage> {
        if bytes.len() as u64 > SOURCE_LIMIT {
            return Err("图片超过解码限制".into());
        }
        let _apartment = super::ole::Apartment::new()?;
        // SAFETY: this worker owns its COM apartment and immutable input buffer.
        // WIC only reads the memory stream; every dependent interface is local.
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = factory.CreateStream()?;
            stream.InitializeFromMemory(bytes)?;
            let decoder = factory.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            let frame = decoder.GetFrame(0)?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height)?;
            if width == 0
                || height == 0
                || width > 16384
                || height > 16384
                || u64::from(width) * u64::from(height) > 64 * 1024 * 1024
            {
                return Err("原图片尺寸超过 16384 边长或 64M 像素限制".into());
            }
            let edge = width.max(height).max(MAX_EDGE);
            let width = (u64::from(width) * u64::from(MAX_EDGE) / u64::from(edge)).max(1) as u32;
            let height = (u64::from(height) * u64::from(MAX_EDGE) / u64::from(edge)).max(1) as u32;
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&frame, width, height, WICBitmapInterpolationModeFant)?;
            let converter = factory.CreateFormatConverter()?;
            converter.Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            let mut data = vec![0u8; width as usize * height as usize * 4];
            converter.CopyPixels(std::ptr::null(), width * 4, &mut data)?;
            let image = RasterImage {
                width,
                height,
                pixels: data
                    .chunks_exact(4)
                    .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
                    .collect(),
            };
            image.validate()?;
            Ok(image)
        }
    }
}
