//! During a popup, Shell's nested callbacks observe the owning surface's
//! catalog only. Labels (which may contain file names) live in memory only.
use super::*;
use desktop_settings::catalog::MenuVisit;
pub(super) use desktop_settings::catalog::{Catalog, Directory};

// A popup's context expires with its command. A tray open must not inherit
// the last object, and a nested shell callback can have another owner.
struct Visit {
    catalog: Rc<RefCell<Catalog>>,
    popup: MenuVisit,
}

type Active = Option<Visit>;
thread_local! { static ACTIVE: RefCell<Active> = const { RefCell::new(None) }; }

pub(super) fn with<R>(catalog: &Rc<RefCell<Catalog>>, f: impl FnOnce() -> R) -> R {
    struct Restore(Active);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVE.replace(self.0.take());
        }
    }
    let _restore = Restore(ACTIVE.replace(Some(Visit {
        catalog: catalog.clone(),
        popup: MenuVisit::default(),
    })));
    f()
}

fn preference<T: Default>(read: impl FnOnce(&Preferences) -> T) -> T {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .map(|v| read(v.catalog.borrow().current()))
            .unwrap_or_default()
    })
}

pub(crate) fn menu_material() -> MenuMaterial {
    preference(|prefs| prefs.material)
}

pub(crate) fn menu_design() -> Design {
    preference(|prefs| prefs.design)
}

pub(crate) fn menu_scope(scope: MenuScope) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(visit) = active {
            visit.popup.begin(scope);
        }
    });
}

pub(crate) fn observe_menu(entries: &[MenuEntry]) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(visit) = active {
            visit
                .catalog
                .borrow_mut()
                .observe(entries, &mut visit.popup);
        }
    });
}

pub(crate) fn hidden(scope: MenuScope, key: &str) -> bool {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .is_some_and(|v| v.catalog.borrow().hidden(scope, key))
    })
}

// Upgrade an unambiguous v1 presentation preference in the session.
// Opening a menu never writes settings; the next explicit save persists it.
pub(crate) fn migrate_key(scope: MenuScope, old: &str, new: &str) {
    ACTIVE.with_borrow(|active| {
        let Some(visit) = active else { return };
        visit.catalog.borrow_mut().migrate_key(scope, old, new);
    });
}

pub(crate) fn organized(scope: MenuScope) -> bool {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .is_some_and(|v| v.catalog.borrow().current().has_tree(scope))
    })
}

pub(crate) fn arrangement(scope: MenuScope, keys: &[String]) -> Option<Vec<MenuNode>> {
    ACTIVE.with_borrow(|active| {
        let catalog = active.as_ref()?.catalog.borrow();
        catalog.current().arrangement(scope, keys)
    })
}

pub(super) fn directory(session: &Rc<RefCell<Catalog>>) -> Directory {
    ACTIVE.with_borrow(|active| {
        let visit = active.as_ref().filter(|v| Rc::ptr_eq(&v.catalog, session));
        session
            .borrow()
            .directory(visit.map(|v| &v.popup), menu::default_entries())
    })
}
