use super::appearance::{Appearance, Rgb};
use serde::{Deserialize, Serialize};

/// An opaque, immutable library key, never a user path or relative traversal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ImageId(String);
impl TryFrom<String> for ImageId {
    type Error = String;
    fn try_from(value: String) -> Result<Self, String> {
        if value.len() != 48 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("图片资源标识无效".into());
        }
        Ok(Self(value.to_ascii_lowercase()))
    }
}
impl From<ImageId> for String {
    fn from(value: ImageId) -> Self {
        value.0
    }
}
impl ImageId {
    pub fn key(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageFit {
    #[default]
    Cover,
    Contain,
    Stretch,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Background {
    pub asset: ImageId,
    pub fit: ImageFit,
    pub opacity: u8,
    pub auto_theme: bool,
}

/// One-time palette from premultiplied BGRA. Ignore almost invisible pixels and
/// unpremultiply before averaging so translucent art does not bias toward black.
pub fn palette(pixels: &[u32]) -> Option<Rgb> {
    let mut total = [0u64; 3];
    let mut weight = 0u64;
    for pixel in pixels.iter().step_by((pixels.len() / 65536).max(1)) {
        let alpha = u64::from(pixel >> 24);
        if alpha < 32 {
            continue;
        }
        for (index, shift) in [16, 8, 0].into_iter().enumerate() {
            total[index] += u64::from((pixel >> shift) & 255) * 255;
        }
        weight += alpha;
    }
    (weight != 0).then(|| {
        Rgb::new(
            (total[0] / weight).min(255) as u8,
            (total[1] / weight).min(255) as u8,
            (total[2] / weight).min(255) as u8,
        )
    })
}
pub fn themed(mut appearance: Appearance, color: Option<Rgb>) -> Appearance {
    if appearance.background.as_ref().is_some_and(|b| b.auto_theme) {
        if let Some(color) = color {
            appearance.body.color = color;
            appearance.title.color = Rgb::new(
                (u16::from(color.r) * 3 / 4) as u8,
                (u16::from(color.g) * 3 / 4) as u8,
                (u16::from(color.b) * 3 / 4) as u8,
            );
            let ink =
                if u32::from(color.r) * 299 + u32::from(color.g) * 587 + u32::from(color.b) * 114
                    > 150000
                {
                    Rgb::new(18, 24, 32)
                } else {
                    Rgb::new(255, 255, 255)
                };
            appearance.text = ink;
            appearance.title_text = if u32::from(appearance.title.color.r) * 299
                + u32::from(appearance.title.color.g) * 587
                + u32::from(appearance.title.color.b) * 114
                > 150000
            {
                Rgb::new(18, 24, 32)
            } else {
                Rgb::new(255, 255, 255)
            };
            appearance.accent = Rgb::new(255 - color.r / 2, 255 - color.g / 2, 255 - color.b / 2);
        }
    }
    appearance
}
