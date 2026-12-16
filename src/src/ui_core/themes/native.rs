use crate::{Emblem, PreviewStyle, ThemeDefinition};

pub const THEME: ThemeDefinition = ThemeDefinition {
    preview: PreviewStyle {
        emblem: Emblem::Windows,
        ..ThemeDefinition::BASE.preview
    },
    ..ThemeDefinition::BASE
};
