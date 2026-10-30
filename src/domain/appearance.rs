use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}
impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
    pub fn parse(value: &str) -> Result<Self, String> {
        let value = value.trim().strip_prefix('#').unwrap_or(value.trim());
        if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("颜色需为 #RRGGBB，例如 #162130".into());
        }
        let number = u32::from_str_radix(value, 16).map_err(|_| "颜色格式无效")?;
        Ok(Self::new(
            (number >> 16) as u8,
            (number >> 8) as u8,
            number as u8,
        ))
    }
}
impl TryFrom<String> for Rgb {
    type Error = String;
    fn try_from(value: String) -> Result<Self, String> {
        Self::parse(&value)
    }
}
impl From<Rgb> for String {
    fn from(value: Rgb) -> Self {
        value.hex()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fill {
    pub color: Rgb,
    pub opacity: u8,
}
impl Fill {
    /// Per-part strength multiplies the independent box opacity control.
    pub fn alpha(&self, box_opacity: u8) -> u8 {
        ((u32::from(self.opacity) * u32::from(box_opacity) + 127) / 255) as u8
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<super::background::Background>,
    pub title: Fill,
    pub body: Fill,
    pub title_text: Rgb,
    pub text: Rgb,
    pub accent: Rgb,
    pub title_visible: bool,
    pub status_visible: bool,
    pub corner_radius: u8,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            background: None,
            title: Fill {
                color: Rgb::new(22, 33, 48),
                opacity: 255,
            },
            body: Fill {
                color: Rgb::new(22, 33, 48),
                opacity: 255,
            },
            title_text: Rgb::new(255, 255, 255),
            text: Rgb::new(255, 255, 255),
            accent: Rgb::new(50, 130, 185),
            title_visible: true,
            status_visible: true,
            corner_radius: 12,
        }
    }
}
impl Appearance {
    pub fn light() -> Self {
        Self {
            title: Fill {
                color: Rgb::new(226, 233, 243),
                opacity: 255,
            },
            body: Fill {
                color: Rgb::new(240, 244, 249),
                opacity: 255,
            },
            title_text: Rgb::new(24, 35, 52),
            text: Rgb::new(24, 35, 52),
            accent: Rgb::new(48, 98, 190),
            ..Default::default()
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.corner_radius > 48 {
            Err("圆角需为 0–48 逻辑像素".into())
        } else {
            Ok(())
        }
    }
}
impl super::organizer::Config {
    pub fn effective_appearance(&self, id: super::organizer::GroupId) -> Appearance {
        self.presentation
            .get(&id)
            .and_then(|p| p.appearance.as_ref())
            .unwrap_or(&self.preferences.appearance)
            .clone()
    }
}
