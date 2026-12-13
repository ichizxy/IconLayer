//! Import once, in display orientation. All subsequent sampling uses the same
//! premultiplied pixels as the crop editor and the desktop compositor.
use crate::{
    AppResult,
    pixels::{Image, fade},
};
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageReader, Limits, Rgba, imageops};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

#[cfg(test)]
mod tests;

const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 32_000_000;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const TOO_LARGE: &str = "图片尺寸过大，请选择较小的图片";
const TOO_LONG: &str = "图片文件不能超过 64 MB";

pub(crate) fn open(path: &Path) -> AppResult<Image> {
    let io_error = |e| format!("无法读取图片：{e}");
    let file = File::open(path).map_err(io_error)?;
    let info = file.metadata().map_err(io_error)?;
    if !info.is_file() {
        return Err("请选择图片文件".into());
    }
    if info.len() > MAX_FILE {
        return Err(TOO_LONG.into());
    }
    // Decode a bounded snapshot, even if another process rewrites the file.
    let mut bytes = Vec::with_capacity(info.len() as usize);
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(TOO_LONG.into());
    }
    // Never unwind through the native editor callback on a malformed input.
    std::panic::catch_unwind(|| decode(bytes)).map_err(|_| "图片已损坏")?
}

fn decode(bytes: Vec<u8>) -> AppResult<Image> {
    let invalid = |e| match e {
        image::ImageError::Limits(_) => TOO_LARGE,
        image::ImageError::Unsupported(_) => "不支持这种图片格式",
        _ => "图片已损坏或无法解码",
    };
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "无法识别图片格式")?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(MAX_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(invalid)?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || u64::from(w) * u64::from(h) > MAX_PIXELS
        || decoder.total_bytes() > MAX_BYTES
    {
        return Err(TOO_LARGE.into());
    }
    let orientation = decoder.orientation().map_err(invalid)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(invalid)?;
    image.apply_orientation(orientation);
    let rgba = image.into_rgba8();
    Ok(Image {
        w: rgba.width() as i32,
        h: rgba.height() as i32,
        data: rgba
            .pixels()
            .map(|&Rgba([r, g, b, a])| fade(u32::from_be_bytes([255, r, g, b]), a.into()))
            .collect(),
    })
}

// Borrow the selected square. Resizing a tight view avoids touching pixels
// outside the crop (including filter taps) or copying the full photograph.
struct Square<'a> {
    image: &'a Image,
    start: usize,
    side: u32,
}

impl GenericImageView for Square<'_> {
    type Pixel = Rgba<u8>;

    fn dimensions(&self) -> (u32, u32) {
        (self.side, self.side)
    }

    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        let i = self.start + y as usize * self.image.w as usize + x as usize;
        let [a, r, g, b] = self.image.data[i].to_be_bytes();
        Rgba([r, g, b, a])
    }
}

pub(crate) fn crop(src: &Image, left: i32, top: i32, side: i32, output: i32) -> AppResult<Image> {
    if !(1..=1024).contains(&output)
        || side <= 0
        || side > src.w.min(src.h)
        || !(0..=src.w - side).contains(&left)
        || !(0..=src.h - side).contains(&top)
        || src.w.checked_mul(src.h).map(|n| n as usize) != Some(src.data.len())
    {
        return Err("图片裁剪范围无效".into());
    }
    let square = Square {
        image: src,
        start: (top * src.w + left) as usize,
        side: side as u32,
    };
    // Positive filter weights keep each premultiplied channel <= alpha.
    let sampled = imageops::resize(&square, output as u32, output as u32, imageops::Triangle);
    Ok(Image {
        w: output,
        h: output,
        data: sampled
            .pixels()
            .map(|&Rgba([r, g, b, a])| u32::from_be_bytes([a, r, g, b]))
            .collect(),
    })
}
