//! During a popup, Shell's nested callbacks observe the owning surface's
//! catalog only. Labels (which may contain file names) live in memory only.
use super::*;
pub(super) use desktop_settings::catalog::{Catalog, Directory};
use desktop_settings::catalog::{MenuRules, MenuVisit, identity::default_entries};

// A popup's context expires with its command. A tray open must not inherit
// the last object, and a nested shell callback can have another owner.
struct Visit {
    catalog: Rc<RefCell<Catalog>>,
    popup: MenuVisit,
    rules: Option<MenuRules>,
    desktop_submenu: bool,
}

type Active = Option<Visit>;
thread_local! { static ACTIVE: RefCell<Active> = const { RefCell::new(None) }; }

pub(super) fn with<R>(
    catalog: &Rc<RefCell<Catalog>>,
    management: bool,
    f: impl FnOnce() -> R,
) -> R {
    struct Restore(Active);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVE.replace(self.0.take());
        }
    }
    let _restore = Restore(ACTIVE.replace(Some(Visit {
        catalog: catalog.clone(),
        popup: MenuVisit::default(),
        rules: catalog.borrow().popup_rules(),
        desktop_submenu: management || catalog.borrow().current().desktop_submenu,
    })));
    f()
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
            .and_then(|v| v.rules.as_ref())
            .is_some_and(|rules| rules.hidden(scope, key))
    })
}

// Upgrade an unambiguous v1 presentation preference in the session.
// Opening a menu never writes settings; the next explicit save persists it.
pub(crate) fn migrate_key(scope: MenuScope, old: &str, new: &str) -> bool {
    ACTIVE.with_borrow_mut(|active| {
        // No active catalog means no conflicting observation and no write.
        let Some(visit) = active else { return true };
        visit
            .catalog
            .borrow_mut()
            .migrate_popup(scope, old, new, visit.rules.as_mut())
    })
}

pub(crate) fn desktop_submenu() -> Option<bool> {
    ACTIVE.with_borrow(|active| active.as_ref().map(|v| v.desktop_submenu))
}

pub(crate) fn menu_organization_enabled() -> bool {
    ACTIVE.with_borrow(|active| active.as_ref().is_some_and(|v| v.rules.is_some()))
}

// A visibility-only preference is a real rule even without a layout tree.
pub(crate) fn has_menu_rules(scope: MenuScope) -> bool {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .and_then(|v| v.rules.as_ref())
            .is_some_and(|rules| rules.current().has_menu_rules(scope))
    })
}

pub(crate) fn menu_style(
    scope: MenuScope,
    key: &str,
) -> (Option<String>, Option<desktop_settings::MenuIcon>) {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .and_then(|v| v.rules.as_ref())
            .map(|rules| {
                let prefs = rules.current();
                (
                    prefs.menu_name(scope, key).map(str::to_owned),
                    prefs.menu_icon(scope, key),
                )
            })
            .unwrap_or_default()
    })
}

pub(crate) fn user_action(scope: MenuScope, key: &str) -> Option<desktop_settings::UserAction> {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()?
            .rules
            .as_ref()?
            .current()
            .user_action(scope, key)
            .cloned()
    })
}

pub(crate) fn organized(scope: MenuScope) -> bool {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .and_then(|v| v.rules.as_ref())
            .is_some_and(|rules| rules.current().has_tree(scope))
    })
}

pub(crate) fn arrangement(scope: MenuScope, keys: &[String]) -> Option<Vec<MenuNode>> {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()?
            .rules
            .as_ref()?
            .current()
            .arrangement(scope, keys)
    })
}

pub(super) fn directory(session: &Rc<RefCell<Catalog>>) -> Directory {
    ACTIVE.with_borrow(|active| {
        let visit = active.as_ref().filter(|v| Rc::ptr_eq(&v.catalog, session));
        session
            .borrow()
            .directory(visit.map(|v| &v.popup), default_entries())
    })
}
