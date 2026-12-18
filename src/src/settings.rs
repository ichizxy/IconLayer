//! Preferences belong to one surface. Only a daily desktop can open user storage.
mod catalog;
pub(crate) mod containers;
mod crop;
pub(crate) mod frame;
mod motion;
mod store;
pub(crate) mod theme;
mod ui;
pub(crate) use ui::IconTargets;

use crate::{AppResult, menu, model::IconSize};
use std::{cell::RefCell, rc::Rc};
use windows::Win32::Foundation::HWND;

pub(crate) use catalog::{
    arrangement, desktop_submenu, has_menu_rules, hidden, menu_organization_enabled, menu_scope,
    menu_style, migrate_key, observe_menu, organized, user_action,
};
#[cfg(test)]
use desktop_settings::organization;
pub(crate) use desktop_settings::{
    Design, LabelStyle, MenuEntry, MenuNode, MenuOrigin, MenuScope, Preferences,
};
#[cfg(test)]
pub(crate) use ui::tests::{EditorCase, inspect_editor, private_session};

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
        let record = store
            .as_ref()
            .and_then(|s| s.as_ref().ok())
            .and_then(store::Store::record);
        let mut current = Preferences::initial(record, checkboxes);
        current.split_history(menu::history_keys());
        Self {
            catalog: Rc::new(RefCell::new(catalog::Catalog::new(current))),
            store: RefCell::new(store),
        }
    }

    pub(crate) fn mode(&self) -> menu::Mode {
        self.catalog.borrow().current().mode
    }

    pub(crate) fn menu_mode(&self) -> menu::Mode {
        let catalog = self.catalog.borrow();
        let prefs = catalog.current();
        prefs
            .menu_renderer
            .resolve(prefs.mode, theme::system_dark())
    }

    pub(crate) fn menu_organization_enabled(&self) -> bool {
        self.catalog.borrow().current().menu_organization
    }

    pub(crate) fn start_menu(&self, overrides: menu::mode::Overrides) {
        let mut prefs = self.current();
        if let Some(renderer) = overrides.renderer {
            prefs.menu_renderer = renderer;
        }
        if let Some(enabled) = overrides.organize {
            prefs.menu_organization = enabled;
        }
        self.catalog.borrow_mut().apply(prefs);
    }

    pub(crate) fn needs_migration(&self) -> bool {
        matches!(&*self.store.borrow(), Some(Ok(store)) if store.needs_migration())
    }

    pub(crate) fn current(&self) -> Preferences {
        self.catalog.borrow().current().clone()
    }

    /// Committed choice only; the host also checks its source and active design.
    pub(crate) fn wallpaper_blur(&self) -> bool {
        self.catalog.borrow().current().wallpaper_blur
    }

    pub(crate) fn live_wallpaper(&self) -> bool {
        self.wallpaper_blur() && store::personal() && matches!(*self.store.borrow(), Some(Ok(_)))
    }

    pub(crate) fn in_menu<R>(&self, f: impl FnOnce() -> R) -> R {
        catalog::with(&self.catalog, false, f)
    }

    pub(crate) fn with_management<R>(&self, f: impl FnOnce() -> R) -> R {
        catalog::with(&self.catalog, true, f)
    }

    pub(crate) fn edit(
        &self,
        owner: HWND,
        current: &Preferences,
    ) -> AppResult<Option<Preferences>> {
        ui::show(
            owner,
            current,
            catalog::directory(&self.catalog),
            IconTargets::default(),
        )
    }
    pub(crate) fn edit_desktop(
        &self,
        owner: HWND,
        current: &Preferences,
        targets: IconTargets,
    ) -> AppResult<Option<Preferences>> {
        ui::show(owner, current, catalog::directory(&self.catalog), targets)
    }

    pub(crate) fn commit(&self, mut prefs: Preferences) -> AppResult<()> {
        prefs.split_history(menu::history_keys());
        if let Some(store) = self.store.borrow_mut().as_mut() {
            let store = store.as_mut().map_err(|e| e.clone())?;
            let next = prefs.for_save(self.catalog.borrow().current(), store.record());
            store.save(&next)?;
        }
        self.catalog.borrow_mut().apply(prefs);
        Ok(())
    }

    /// A launch option or a capacity fallback affects this session only.
    pub(crate) fn start_view(&self, mode: menu::Mode, size: Option<IconSize>) {
        self.catalog.borrow_mut().start_view(mode, size);
    }
}

#[cfg(test)]
mod tests;
