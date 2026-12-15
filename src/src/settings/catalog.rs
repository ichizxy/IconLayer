//! During a popup, Shell's nested callbacks observe the owning surface's
//! catalog only. Labels (which may contain file names) live in memory only.
use super::*;
use std::collections::BTreeMap;

// A popup's context expires with its command. A tray open must not inherit
// the last object, and a nested shell callback can have another owner.
struct Visit {
    catalog: Rc<RefCell<Catalog>>,
    scope: Option<MenuScope>,
    order: Vec<usize>,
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
        scope: None,
        order: Vec::new(),
    })));
    f()
}

fn preference<T: Default>(read: impl FnOnce(&Preferences) -> T) -> T {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .map(|v| read(&v.catalog.borrow().current))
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
            visit.scope = Some(scope);
            visit.order.clear();
        }
    });
}

pub(crate) fn observe_menu(entries: &[MenuEntry]) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(visit) = active {
            visit
                .catalog
                .borrow_mut()
                .observe(entries, &mut visit.order);
        }
    });
}

pub(crate) fn hidden(scope: MenuScope, key: &str) -> bool {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .is_some_and(|v| v.catalog.borrow().masked.contains(&(scope, key.into())))
    })
}

// Upgrade an unambiguous v1 presentation preference in the session.
// Opening a menu never writes settings; the next explicit save persists it.
pub(crate) fn migrate_key(scope: MenuScope, old: &str, new: &str) {
    ACTIVE.with_borrow(|active| {
        let Some(visit) = active else { return };
        let mut catalog = visit.catalog.borrow_mut();
        if !catalog.index.contains_key(&(scope, old.into()))
            && catalog.current.migrate_key(scope, old, new)
        {
            catalog.masked = catalog.current.masked();
        }
    });
}

pub(crate) fn organized(scope: MenuScope) -> bool {
    ACTIVE.with_borrow(|active| {
        active
            .as_ref()
            .is_some_and(|v| v.catalog.borrow().current.has_tree(scope))
    })
}

pub(crate) fn arrangement(scope: MenuScope, keys: &[String]) -> Option<Vec<MenuNode>> {
    ACTIVE.with_borrow(|active| {
        let catalog = active.as_ref()?.catalog.borrow();
        catalog.current.arrangement(scope, keys)
    })
}

pub(super) struct Catalog {
    pub current: Preferences,
    masked: BTreeSet<(MenuScope, String)>,
    observed: Vec<MenuEntry>,
    index: BTreeMap<(MenuScope, String), usize>,
}

impl Catalog {
    pub fn new(current: Preferences) -> Self {
        Self {
            masked: current.masked(),
            current,
            observed: Vec::new(),
            index: BTreeMap::new(),
        }
    }

    pub fn apply(&mut self, current: Preferences) {
        self.masked = current.masked();
        self.current = current;
    }

    fn observe(&mut self, entries: &[MenuEntry], order: &mut Vec<usize>) {
        for entry in entries {
            let key = (entry.scope, entry.key.clone());
            if let Some(&i) = self.index.get(&key) {
                self.observed[i].clone_from(entry);
                order.push(i);
            } else if self.observed.len() < 4096 || self.masked.contains(&key) {
                order.push(self.observed.len());
                self.index.insert(key, self.observed.len());
                self.observed.push(entry.clone());
            }
        }
    }
}

pub(super) struct Directory {
    pub initial: Option<MenuScope>,
    pub entries: Vec<MenuEntry>,
    pub observed: BTreeSet<MenuScope>,
    pub unknown: BTreeSet<(MenuScope, String)>,
}

impl Directory {
    pub(super) fn roots(&self, scope: MenuScope) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| e.scope == scope && e.trail.is_empty())
            .map(|e| e.key.clone())
            .collect()
    }
}

pub(super) fn directory(session: &Rc<RefCell<Catalog>>) -> Directory {
    let catalog = session.borrow();
    ACTIVE.with_borrow(|active| {
        let visit = active.as_ref().filter(|v| Rc::ptr_eq(&v.catalog, session));
        let initial = visit.and_then(|v| v.scope);
        let mut entries = Vec::new();
        let mut seen = vec![false; catalog.observed.len()];
        let observed = catalog
            .observed
            .iter()
            .map(|e| e.scope)
            .collect::<BTreeSet<_>>();
        // Lead with this exact popup, including its filtered items, before
        // previously encountered commands from other objects of that kind.
        for i in visit
            .into_iter()
            .flat_map(|v| v.order.iter().copied())
            .chain(0..catalog.observed.len())
        {
            if !std::mem::replace(&mut seen[i], true) {
                entries.push(catalog.observed[i].clone());
            }
        }
        let mut unknown = catalog.current.hidden.clone();
        unknown.retain(|key| !catalog.index.contains_key(key) && !organization::folder_key(&key.1));
        for entry in menu::default_entries() {
            let hidden = unknown.remove(&(entry.scope, entry.key.clone()));
            if hidden || !observed.contains(&entry.scope) {
                entries.push(entry);
            }
        }
        Directory {
            initial,
            entries,
            observed,
            unknown,
        }
    })
}
