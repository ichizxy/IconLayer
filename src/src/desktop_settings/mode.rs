use crate::Design;
pub use ui_core::ColorScheme;

/// A stored design ID. The original names remain available to v1 callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode(Design);

impl Mode {
    #[allow(non_upper_case_globals)]
    pub const Builtin: Self = Self(Design::Day);
    #[allow(non_upper_case_globals)]
    pub const Custom: Self = Self(Design::Night);
    #[allow(non_upper_case_globals)]
    pub const Native: Self = Self(Design::Native);

    /// Resolved storage and CLI choices. Use Theme::ALL for the picker.
    pub const ALL: [Self; Design::ALL.len()] = {
        let mut modes = [Self(Design::INITIAL); Design::ALL.len()];
        let mut i = 0;
        while i < modes.len() {
            modes[i] = Self(Design::ALL[i]);
            i += 1;
        }
        modes
    };

    pub const fn from_design(design: Design) -> Self {
        Self(design)
    }

    pub const fn design(self) -> Design {
        self.0
    }

    /// None means follow the system, never persist its snapshot.
    pub fn fixed_scheme(self) -> Option<ColorScheme> {
        self.0.definition().scheme
    }

    pub fn resolve_scheme(self, system: ColorScheme) -> ColorScheme {
        self.fixed_scheme().unwrap_or(system)
    }

    pub fn id(self) -> &'static str {
        self.0.id()
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Design::from_id(id).map(Self)
    }

    /// Legacy command aliases are not storage keys.
    pub fn name(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Custom => "custom",
            _ => self.id(),
        }
    }

    pub fn label(self) -> &'static str {
        self.0.label()
    }
}

/// Only the renderer follows the legacy mode on migration or explicit CLI use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuRenderer {
    Native,
    Custom,
}

impl MenuRenderer {
    pub fn legacy(mode: Mode) -> Self {
        if mode == Mode::Native {
            Self::Native
        } else {
            Self::Custom
        }
    }

    pub fn resolve(self, theme: Mode, system_dark: bool) -> Mode {
        match self {
            Self::Native => Mode::Native,
            Self::Custom if theme != Mode::Native => theme,
            Self::Custom if system_dark => Mode::Custom,
            Self::Custom => Mode::Builtin,
        }
    }
}
