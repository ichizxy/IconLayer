//! Preferences belong to one surface. Only a daily desktop can open user storage.
mod catalog;
pub(crate) mod containers;
pub(crate) mod frame;
mod motion;
mod organization;
mod store;
pub(crate) mod theme;
mod ui;

use crate::{AppResult, menu, model::IconSize, render::LabelStyle, text::LabelFont};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};
use windows::Win32::Foundation::HWND;

pub(crate) use catalog::{
    arrangement, hidden, menu_design, menu_material, menu_scope, migrate_key, observe_menu,
    organized,
};
pub(crate) use organization::{MenuNode, Organization};
#[cfg(test)]
pub(crate) use ui::tests::{EditorCase, inspect_editor, private_session};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub(crate) enum MenuScope {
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
pub(crate) struct MenuEntry {
    pub scope: MenuScope,
    pub key: String,
    pub label: String,
    pub trail: Vec<String>,
    pub origin: MenuOrigin,
}

/// Only leaves with a unique canonical verb on an unambiguous path can
/// leave their native group. The path contains opaque ancestor keys only.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) enum MenuOrigin {
    #[default]
    Fixed,
    Branch(Option<String>),
    Leaf(Vec<String>),
    Management,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MenuMaterial {
    #[default]
    Default,
    Cloud,
    Acrylic,
    Glass,
}

pub(crate) use ui_core::Design;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Preferences {
    pub mode: menu::Mode,
    pub material: MenuMaterial,
    pub design: Design,
    pub wallpaper_blur: bool,
    pub size: Option<IconSize>,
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
            mode: menu::Mode::Builtin,
            material: MenuMaterial::Default,
            design: Design::INITIAL,
            wallpaper_blur: false,
            size: None,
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

/// Parsing a preview or an isolated check must never resolve a user path.
pub(crate) fn startup_mode() -> menu::Mode {
    if store::personal()
        && let Ok(store) = store::Store::daily()
        && let Some(record) = store.record()
    {
        return record.mode;
    }
    Preferences::default().mode
}

pub(crate) struct Session {
    catalog: Rc<RefCell<catalog::Catalog>>,
    store: RefCell<Option<AppResult<store::Store>>>,
}

impl Session {
    pub(crate) fn new(daily: bool, checkboxes: bool) -> Self {
        Self::open(
            (daily && store::personal()).then(store::Store::daily),
            checkboxes,
        )
    }

    #[cfg(test)]
    pub(crate) fn fixture(root: std::path::PathBuf) -> Self {
        assert!(crate::check::isolated());
        Self::open(Some(store::Store::open(root)), true)
    }

    fn open(store: Option<AppResult<store::Store>>, checkboxes: bool) -> Self {
        let mut current = match &store {
            Some(Ok(store)) => store.record().cloned(),
            _ => None,
        }
        .unwrap_or(Preferences {
            checkboxes,
            ..Default::default()
        });
        current.split_history();
        Self {
            catalog: Rc::new(RefCell::new(catalog::Catalog::new(current))),
            store: RefCell::new(store),
        }
    }

    pub(crate) fn current(&self) -> Preferences {
        self.catalog.borrow().current.clone()
    }

    /// Committed choice only; the host also checks its source and active design.
    pub(crate) fn wallpaper_blur(&self) -> bool {
        self.catalog.borrow().current.wallpaper_blur
    }

    pub(crate) fn live_wallpaper(&self) -> bool {
        self.wallpaper_blur() && store::personal() && matches!(*self.store.borrow(), Some(Ok(_)))
    }

    pub(crate) fn in_menu<R>(&self, f: impl FnOnce() -> R) -> R {
        catalog::with(&self.catalog, f)
    }

    pub(crate) fn edit(
        &self,
        owner: HWND,
        current: &Preferences,
    ) -> AppResult<Option<Preferences>> {
        ui::show(owner, current, catalog::directory(&self.catalog))
    }

    pub(crate) fn commit(&self, mut prefs: Preferences) -> AppResult<()> {
        prefs.split_history();
        if let Some(store) = self.store.borrow_mut().as_mut() {
            let store = store.as_mut().map_err(|e| e.clone())?;
            // Compare against what the user saw, but keep the stored intent
            // for launch overrides and capacity fallbacks they didn't edit.
            let current = &self.catalog.borrow().current;
            let defaults = Preferences::default();
            let saved = store.record().unwrap_or(&defaults);
            let mut next = prefs.clone();
            if prefs.mode == current.mode {
                next.mode = saved.mode;
            }
            if prefs.size == current.size {
                next.size = saved.size;
            }
            store.save(&next)?;
        }
        self.catalog.borrow_mut().apply(prefs);
        Ok(())
    }

    /// A launch option or a capacity fallback affects this session only.
    pub(crate) fn start_view(&self, mode: menu::Mode, size: Option<IconSize>) {
        let mut catalog = self.catalog.borrow_mut();
        catalog.current.mode = mode;
        catalog.current.size = size;
    }
}

#[cfg(test)]
mod tests;
