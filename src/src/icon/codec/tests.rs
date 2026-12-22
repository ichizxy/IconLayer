use super::*;
use image::{
    Frame, ImageEncoder, ImageFormat, RgbaImage,
    codecs::{gif::GifEncoder, jpeg::JpegEncoder},
};
use std::fs;

fn encode(format: ImageFormat, pixel: [u8; 4]) -> Vec<u8> {
    let sample = RgbaImage::from_pixel(4, 3, Rgba(pixel));
    let mut data = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(sample)
        .write_to(&mut data, format)
        .unwrap();
    data.into_inner()
}

#[test]
fn imports_supported_formats_by_content() {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("icon-codec").unwrap();
    for format in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Bmp,
        ImageFormat::WebP,
        ImageFormat::Gif,
        ImageFormat::Ico,
        ImageFormat::Tiff,
    ] {
        let path = root.join(format!("图像 {format:?}.dat"));
        fs::write(&path, encode(format, [100, 100, 100, 255])).unwrap();
        let image = open(&path).unwrap_or_else(|e| panic!("{format:?}: {e}"));
        assert_eq!((image.w, image.h), (4, 3));
        assert_eq!(image.data, vec![0xff646464; 12], "{format:?}");
    }
    assert!(open(&root.join("missing.png")).is_err());
}

#[test]
fn unpack_matches_rgba_reference_for_mixed_pixels_and_odd_widths() {
    let sample = RgbaImage::from_fn(17, 5, |x, y| {
        Rgba([
            x as u8 * 15,
            y as u8 * 60,
            (x + y) as u8 * 7,
            (x * y) as u8 * 3,
        ])
    });
    let sample = DynamicImage::ImageRgba8(sample);
    for src in [
        DynamicImage::ImageLuma8(sample.to_luma8()),
        DynamicImage::ImageLumaA8(sample.to_luma_alpha8()),
        DynamicImage::ImageRgb8(sample.to_rgb8()),
        DynamicImage::ImageRgba16(sample.to_rgba16()),
        sample,
    ] {
        let mut encoded = Cursor::new(Vec::new());
        src.write_to(&mut encoded, ImageFormat::Png).unwrap();
        let expected = src
            .to_rgba8()
            .pixels()
            .map(|&Rgba([r, g, b, a])| fade(u32::from_be_bytes([255, r, g, b]), a.into()))
            .collect::<Vec<_>>();
        assert_eq!(
            decode(encoded.into_inner()).unwrap().data,
            expected,
            "{:?}",
            src.color()
        );
    }
}

#[test]
fn uses_only_first_gif_frame() {
    let mut bytes = Vec::new();
    let mut encoder = GifEncoder::new(&mut bytes);
    for color in [[0, 255, 0, 255], [255, 0, 0, 255]] {
        let frame = Frame::new(RgbaImage::from_pixel(2, 2, Rgba(color)));
        encoder.encode_frame(frame).unwrap();
    }
    drop(encoder);
    assert_eq!(decode(bytes).unwrap().data, vec![0xff00ff00; 4]);
}

#[test]
fn rotates_jpeg_before_selecting_pixels() {
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 100);
    // Little-endian TIFF IFD, Orientation = 6 (90 degrees clockwise).
    encoder
        .set_exif_metadata(vec![
            73, 73, 42, 0, 8, 0, 0, 0, 1, 0, 18, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
        ])
        .unwrap();
    let mut pixels = [0u8; 128];
    pixels[64..].fill(255);
    encoder
        .encode(&pixels, 8, 16, image::ExtendedColorType::L8)
        .unwrap();
    let image = decode(bytes).unwrap();
    assert_eq!((image.w, image.h), (16, 8));
    assert_eq!(crop(&image, 0, 0, 8, 1).unwrap().data, [0xffffffff]);
    assert_eq!(crop(&image, 8, 0, 8, 1).unwrap().data, [0xff000000]);
}

#[test]
fn crops_in_premultiplied_space_without_bleeding() {
    let mut image = decode(encode(ImageFormat::Png, [255, 128, 32, 128])).unwrap();
    assert_eq!(image.data[0], 0x80804010);
    let clear = decode(encode(ImageFormat::Png, [0, 255, 0, 0])).unwrap();
    assert_eq!(clear.data[0], 0);
    image.data[6] = 0xffff0000;
    image.data[7] = clear.data[0];
    image.data[10] = 0xffff0000;
    image.data[11] = clear.data[0];
    assert_eq!(
        crop(&image, 2, 1, 2, 2).unwrap().data,
        [0xffff0000, 0, 0xffff0000, 0]
    );
    assert_eq!(crop(&image, 2, 1, 2, 1).unwrap().data, [0x80800000]);
    assert_eq!(
        crop(&image, 1, 2, 1, 256).unwrap().data,
        vec![0x80804010; 256 * 256]
    );
}

#[test]
fn rejects_invalid_and_overflowing_selections() {
    let mut image = Image {
        w: 2,
        h: 2,
        data: vec![0; 4],
    };
    for (x, y, side, out) in [
        (-1, 0, 1, 1),
        (0, 1, 2, 1),
        (0, 0, 0, 1),
        (i32::MAX, 0, 1, 1),
        (1, 0, i32::MAX, 1),
        (0, 0, 1, 0),
        (0, 0, 1, i32::MAX),
    ] {
        assert!(crop(&image, x, y, side, out).is_err());
    }
    image.data.pop();
    assert!(crop(&image, 0, 0, 2, 1).is_err());
}

#[test]
fn rejects_corrupt_and_oversized_headers_before_decoding() {
    let mut bytes = encode(ImageFormat::Png, [0; 4]);
    assert!(decode(bytes[..18].to_vec()).is_err());
    assert!(decode(vec![0; 64]).is_err());
    // Keep a valid IHDR CRC, but provide no corresponding large pixel buffer.
    for (w, h) in [(16_385u32, 1u32), (6_000, 6_000)] {
        bytes[16..20].copy_from_slice(&w.to_be_bytes());
        bytes[20..24].copy_from_slice(&h.to_be_bytes());
        let crc = crc32fast::hash(&bytes[12..29]);
        bytes[29..33].copy_from_slice(&crc.to_be_bytes());
        assert_eq!(decode(bytes.clone()).err().as_deref(), Some(TOO_LARGE));
    }
}
