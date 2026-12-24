//! Surface preferences, menu organization and the bounded settings format.
//! The host supplies menu identities and owns storage and all UI effects.
#![forbid(unsafe_code)]

pub mod catalog;
pub mod codec;
pub mod collection;
mod grouping;
mod rules;
pub use rules::{MenuIcon, UserAction};
pub mod icons;
pub mod layout;
mod mode;
pub mod organization;
pub mod tree;

pub use icon_kernel::command::IconSize;
pub use mode::{ColorScheme, MenuRenderer, Mode};
pub use organization::{MenuNode, Organization};
use std::collections::BTreeSet;
pub use ui_core::{Design, Theme, text::LabelFont};

type AppResult<T> = Result<T, String>;

pub const GRID_RANGE: std::ops::RangeInclusive<u16> = 48..=256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelStyle {
    Native,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub enum MenuScope {
    Desktop,
    File,
    Folder,
    Multiple,
    RecycleBin,
    Other,
}

impl MenuScope {
    pub const ALL: [Self; 6] = [
        Self::Desktop,
        Self::File,
        Self::Folder,
        Self::Multiple,
        Self::RecycleBin,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Desktop => "桌面空白处",
            Self::File => "文件",
            Self::Folder => "文件夹",
            Self::Multiple => "多选",
            Self::RecycleBin => "回收站",
            Self::Other => "其他",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub scope: MenuScope,
    pub key: String,
    pub label: String,
    pub trail: Vec<String>,
    pub origin: MenuOrigin,
}

impl MenuEntry {
    /// A live popup can still present an ambiguous slot, but that slot
    /// cannot identify an item on the next popup.
    pub fn persistent(&self) -> bool {
        !self.key.starts_with('~')
    }
}

/// Only leaves with a unique canonical verb on an unambiguous path can
/// leave their native group. The path contains opaque ancestor keys only.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum MenuOrigin {
    #[default]
    Fixed,
    Branch(Option<String>),
    Leaf(Vec<String>),
    Management,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    pub collection: collection::Rules,
    pub mode: Mode,
    pub menu_renderer: MenuRenderer,
    pub menu_organization: bool,
    pub desktop_submenu: bool,
    pub wallpaper_blur: bool,
    pub size: Option<IconSize>,
    /// Desktop cell width and height in DIPs; None tracks Explorer on each display.
    pub grid_spacing: Option<(u16, u16)>,
    pub icons: icons::Styles,
    pub label_style: LabelStyle,
    pub label_font: LabelFont,
    pub show_labels: bool,
    pub badges: bool,
    pub checkboxes: bool,
    pub hidden: BTreeSet<(MenuScope, String)>,
    pub organization: Organization,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            collection: Default::default(),
            mode: Mode::Builtin,
            menu_renderer: MenuRenderer::Native,
            menu_organization: false,
            desktop_submenu: false,
            wallpaper_blur: false,
            size: None,
            grid_spacing: None,
            icons: Default::default(),
            label_style: LabelStyle::Native,
            label_font: LabelFont::default(),
            show_labels: true,
            badges: true,
            checkboxes: true,
            hidden: BTreeSet::new(),
            organization: Organization::default(),
        }
    }
}

impl Preferences {
    /// A missing record inherits the owner's checkbox policy. Never replace an
    /// explicit stored value with that launch default.
    pub fn initial(record: Option<&Self>, checkboxes: bool) -> Self {
        record.cloned().unwrap_or_else(|| Self {
            checkboxes,
            ..Self::default()
        })
    }

    /// The editor shows the effective mode, icon size and grid. Persist only actual
    /// edits to these fields, not CLI overrides or temporary capacity fallbacks.
    pub fn for_save(&self, current: &Self, stored: Option<&Self>) -> Self {
        let defaults = Self::default();
        let saved = stored.unwrap_or(&defaults);
        let mut next = self.clone();
        if self.mode == current.mode {
            next.mode = saved.mode;
        }
        if self.menu_renderer == current.menu_renderer {
            next.menu_renderer = saved.menu_renderer;
        }
        if self.menu_organization == current.menu_organization {
            next.menu_organization = saved.menu_organization;
        }
        if self.size == current.size {
            next.size = saved.size;
        }
        if self.grid_spacing == current.grid_spacing {
            next.grid_spacing = saved.grid_spacing;
        }
        next
    }
}

#[cfg(test)]
mod tests;
