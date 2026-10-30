//! Packed hex avoids a JSON Value allocation per pixel during format checks.
use crate::application::images::{MAX_EDGE, PIXEL_LIMIT, RasterImage};
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PackedImage {
    width: u32,
    height: u32,
    bgra: String,
}
impl PackedImage {
    pub fn pack(image: RasterImage) -> Result<Self, String> {
        image.validate()?;
        const HEX: &[u8] = b"0123456789abcdef";
        let mut bgra = String::with_capacity(image.bytes() * 2);
        for pixel in image.pixels {
            for byte in pixel.to_le_bytes() {
                bgra.push(HEX[(byte >> 4) as usize] as char);
                bgra.push(HEX[(byte & 15) as usize] as char);
            }
        }
        Ok(Self {
            width: image.width,
            height: image.height,
            bgra,
        })
    }
    pub fn unpack(self) -> Result<RasterImage, String> {
        let count = u64::from(self.width) * u64::from(self.height);
        if self.width == 0
            || self.height == 0
            || self.width > MAX_EDGE
            || self.height > MAX_EDGE
            || count > PIXEL_LIMIT as u64
            || count * 8 != self.bgra.len() as u64
        {
            return Err("主题图片尺寸或数据长度无效".into());
        }
        let digit = |b: u8| -> Result<u32, String> {
            match b {
                b'0'..=b'9' => Ok(u32::from(b - b'0')),
                b'a'..=b'f' => Ok(u32::from(b - b'a' + 10)),
                b'A'..=b'F' => Ok(u32::from(b - b'A' + 10)),
                _ => Err("主题图片数据无效".into()),
            }
        };
        let mut pixels = Vec::with_capacity(count as usize);
        for pixel in self.bgra.as_bytes().chunks_exact(8) {
            let mut value = 0;
            for (index, pair) in pixel.chunks_exact(2).enumerate() {
                value |= (digit(pair[0])? * 16 + digit(pair[1])?) << (index * 8);
            }
            pixels.push(value);
        }
        let image = RasterImage {
            width: self.width,
            height: self.height,
            pixels,
        };
        image.validate()?;
        Ok(image)
    }
}
