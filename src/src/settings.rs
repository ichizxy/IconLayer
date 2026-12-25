//! Preferences belong to one surface. Only a daily desktop can open user storage.
mod catalog;
pub(crate) mod containers;
mod crop;
pub(crate) mod frame;
mod motion;
mod store;
pub(crate) mod theme;
mod ui;
pub(crate) use ui::browse as choose_path;
pub(crate) use ui::{IconTargets, collection};

use crate::{AppResult, model::IconSize};
use desktop_settings::{MenuRenderer, Mode, catalog::identity::history_keys};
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
pub(crate) fn startup_mode() -> Mode {
    if crate::session::personal()
        && let Ok(store) = store::Store::daily()
        && let Some(record) = store.record()
    {
        return record.mode;
    }
    Preferences::default().mode
}

#[derive(Clone, Debug)]
pub(crate) struct ArchiveDisplay {
    pub screens: Vec<ArchiveScreen>,
    pub loose: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ArchiveScreen {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

pub(crate) const DAILY_SLOTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArchiveKind {
    Manual,
    Daily,
    Recovery,
}

#[derive(Clone, Debug)]
pub(crate) struct ArchiveInfo {
    pub id: String,
    pub created: String,
    pub icons: usize,
    pub custom: usize,
    pub panels: usize,
    pub kind: ArchiveKind,
    pub display: Option<ArchiveDisplay>,
}

pub(crate) trait Archives {
    /// Newest first.
    fn list(&self) -> AppResult<Vec<ArchiveInfo>>;
    fn open_folder(&self) -> AppResult<()>;
    fn save(&self) -> AppResult<()>;
    fn load(&self, id: &str) -> AppResult<()>;
    fn delete(&self, id: &str) -> AppResult<()>;
}

pub(crate) struct Session {
    catalog: Rc<RefCell<catalog::Catalog>>,
    store: RefCell<Option<AppResult<store::Store>>>,
}

impl Session {
    pub(crate) fn new(daily: bool, checkboxes: bool) -> Self {
        Self::open(
            (daily && crate::session::personal()).then(store::Store::daily),
            checkboxes,
        )
    }

    #[cfg(test)]
    pub(crate) fn fixture(root: std::path::PathBuf) -> Self {
        assert!(crate::session::isolated());
        Self::open(Some(store::Store::open(root)), true)
    }

    fn open(store: Option<AppResult<store::Store>>, checkboxes: bool) -> Self {
        let record = store
            .as_ref()
            .and_then(|s| s.as_ref().ok())
            .and_then(store::Store::record);
        let mut current = Preferences::initial(record, checkboxes);
        current.split_history(history_keys());
        Self {
            catalog: Rc::new(RefCell::new(catalog::Catalog::new(current))),
            store: RefCell::new(store),
        }
    }

    pub(crate) fn mode(&self) -> Mode {
        self.catalog.borrow().current().mode
    }

    pub(crate) fn menu_mode(&self) -> Mode {
        let catalog = self.catalog.borrow();
        let prefs = catalog.current();
        prefs
            .menu_renderer
            .resolve(prefs.mode, theme::system_dark())
    }

    pub(crate) fn menu_organization_enabled(&self) -> bool {
        self.catalog.borrow().current().menu_organization
    }

    /// Override only the options specified for this session.
    pub(crate) fn start_menu(&self, renderer: Option<MenuRenderer>, organize: Option<bool>) {
        let mut prefs = self.current();
        if let Some(renderer) = renderer {
            prefs.menu_renderer = renderer;
        }
        if let Some(enabled) = organize {
            prefs.menu_organization = enabled;
        }
        self.catalog.borrow_mut().apply(prefs);
    }

    pub(crate) fn needs_migration(&self) -> bool {
        matches!(&*self.store.borrow(), Some(Ok(store)) if store.needs_migration())
    }

    pub(crate) fn automatic_collection(&self) -> bool {
        self.catalog.borrow().current().collection.automatic
    }

    pub(crate) fn current(&self) -> Preferences {
        self.catalog.borrow().current().clone()
    }

    pub(crate) fn storage_ready(&self) -> bool {
        matches!(*self.store.borrow(), Some(Ok(_)))
    }

    /// Committed choice only; the host also checks its source and active design.
    pub(crate) fn wallpaper_blur(&self) -> bool {
        self.catalog.borrow().current().wallpaper_blur
    }

    pub(crate) fn live_wallpaper(&self) -> bool {
        self.wallpaper_blur() && crate::session::personal() && self.storage_ready()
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
        self.edit_desktop(owner, current, IconTargets::default(), None)
    }
    pub(crate) fn edit_desktop(
        &self,
        owner: HWND,
        current: &Preferences,
        targets: IconTargets,
        archives: Option<&dyn Archives>,
    ) -> AppResult<Option<Preferences>> {
        self.edit_desktop_with_grid(owner, current, targets, archives, &mut |_| Ok(()))
    }

    /// Preview the draft on the owner thread; only a returned Some can be committed.
    pub(crate) fn edit_desktop_with_grid(
        &self,
        owner: HWND,
        current: &Preferences,
        targets: IconTargets,
        archives: Option<&dyn Archives>,
        preview: &mut dyn FnMut(&Preferences) -> AppResult<()>,
    ) -> AppResult<Option<Preferences>> {
        ui::show(
            owner,
            current,
            catalog::directory(&self.catalog),
            targets,
            archives,
            preview,
        )
    }

    pub(crate) fn commit(&self, mut prefs: Preferences) -> AppResult<()> {
        prefs.split_history(history_keys());
        if let Some(store) = self.store.borrow_mut().as_mut() {
            let store = store.as_mut().map_err(|e| e.clone())?;
            let next = prefs.for_save(self.catalog.borrow().current(), store.record());
            store.save(&next)?;
        }
        self.catalog.borrow_mut().apply(prefs);
        Ok(())
    }

    /// The effective size can be a temporary capacity fallback. Compensate
    /// with the stored choice, never the projected one. The second error
    /// field tells the host whether the recovery point is still needed.
    pub(crate) fn commit_archive(
        &self,
        next: &Preferences,
        finish: impl FnOnce() -> AppResult<()>,
    ) -> Result<(), (String, bool)> {
        let mut storage = self.store.borrow_mut();
        if let Some(store) = storage.as_mut() {
            let store = store.as_mut().map_err(|e| (e.clone(), false))?;
            let prior = store.record().cloned().unwrap_or_default();
            let saved = Preferences {
                size: next.size,
                grid_spacing: next.grid_spacing,
                icons: next.icons.clone(),
                ..prior.clone()
            };
            let changed = saved != prior;
            if changed {
                store.save(&saved).map_err(|e| (e, false))?;
            }
            if let Err(error) = finish() {
                return Err((error, changed && store.save(&prior).is_err()));
            }
        } else {
            finish().map_err(|e| (e, false))?;
        }
        self.catalog.borrow_mut().apply(next.clone());
        Ok(())
    }

    /// A launch option or a capacity fallback affects this session only.
    pub(crate) fn start_view(&self, mode: Mode, size: Option<IconSize>) {
        self.catalog.borrow_mut().start_view(mode, size);
    }

    pub(crate) fn start_view_with_grid(
        &self,
        mode: Mode,
        size: Option<IconSize>,
        spacing: Option<(u16, u16)>,
    ) {
        self.catalog
            .borrow_mut()
            .start_view_with_grid(mode, size, spacing);
    }
}

#[cfg(test)]
mod tests;
