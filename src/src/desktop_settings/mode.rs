#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Native,
    Builtin,
    Custom,
}

impl Mode {
    /// Stable picker order shared by the editor and both menu presenters.
    pub const ALL: [Self; 3] = [Self::Builtin, Self::Custom, Self::Native];

    /// v1 settings and canonical CLI spelling.
    pub fn id(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Builtin => "day",
            Self::Custom => "night",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.id() == id)
    }

    /// Stable command names, also accepted as aliases on the CLI only.
    pub fn name(self) -> &'static str {
        match self {
            Self::Native => self.id(),
            Self::Builtin => "builtin",
            Self::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Builtin => "白天模式",
            Self::Custom => "夜晚模式",
            Self::Native => "原生模式",
        }
    }
}
