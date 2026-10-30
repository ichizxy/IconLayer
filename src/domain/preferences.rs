use serde::{Deserialize, Serialize};

/// Supported animation rates. Invalid persisted values are rejected on load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub enum FrameRate {
    Fps30,
    #[default]
    Fps60,
    Fps90,
    Fps120,
}
impl FrameRate {
    pub const ALL: [Self; 4] = [Self::Fps30, Self::Fps60, Self::Fps90, Self::Fps120];
    pub fn fps(self) -> u16 {
        self.into()
    }
}
impl From<FrameRate> for u16 {
    fn from(value: FrameRate) -> Self {
        match value {
            FrameRate::Fps30 => 30,
            FrameRate::Fps60 => 60,
            FrameRate::Fps90 => 90,
            FrameRate::Fps120 => 120,
        }
    }
}
impl TryFrom<u16> for FrameRate {
    type Error = &'static str;
    fn try_from(value: u16) -> Result<Self, Self::Error> {
        match value {
            30 => Ok(Self::Fps30),
            60 => Ok(Self::Fps60),
            90 => Ok(Self::Fps90),
            120 => Ok(Self::Fps120),
            _ => Err("动画帧率必须为 30、60、90 或 120"),
        }
    }
}
