use crate::Design;

/// Effective colors, independent of the design and the rendering backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorScheme {
    Light,
    Dark,
}

/// The persisted theme choice. Variant names are kept for compatibility;
/// views use the scheme methods rather than interpreting these names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Native,
    Builtin,
    Custom,
}

impl Mode {
    /// Stable picker order shared by the editor and both menu presenters.
    pub const ALL: [Self; 3] = [Self::Builtin, Self::Custom, Self::Native];

    /// None means follow the system, not a fixed fallback color.
    pub fn fixed_scheme(self) -> Option<ColorScheme> {
        match self {
            Self::Builtin => Some(ColorScheme::Light),
            Self::Custom => Some(ColorScheme::Dark),
            Self::Native => None,
        }
    }

    /// The host supplies the current system scheme; never persist its snapshot.
    pub fn resolve_scheme(self, system: ColorScheme) -> ColorScheme {
        self.fixed_scheme().unwrap_or(system)
    }

    /// UI design is derived from the persisted mode, never stored separately.
    pub fn design(self) -> Design {
        match self {
            Self::Builtin => Design::Day,
            Self::Custom => Design::Night,
            Self::Native => Design::Native,
        }
    }

    /// v1 settings and canonical CLI spelling.
    pub fn id(self) -> &'static str {
        self.design().id()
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
        self.design().label()
    }
}
