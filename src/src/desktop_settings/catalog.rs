//! In-memory menu observations for one surface. Captions never enter the codec.
use super::*;
use std::collections::BTreeMap;

pub mod identity;

// Even at capacity, retain newly identified hidden commands so the user can
// make them visible again.
const MAX_OBSERVED: usize = 4096;

#[derive(Default)]
pub struct MenuVisit {
    scope: Option<MenuScope>,
    order: Vec<usize>,
}

impl MenuVisit {
    pub fn begin(&mut self, scope: MenuScope) {
        self.scope = Some(scope);
        self.order.clear();
    }
}

pub struct Catalog {
    current: Preferences,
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

    pub fn current(&self) -> &Preferences {
        &self.current
    }

    /// A launch option or a capacity fallback affects this session only.
    pub fn start_view(&mut self, mode: Mode, size: Option<IconSize>) {
        self.current.mode = mode;
        self.current.size = size;
    }

    pub fn hidden(&self, scope: MenuScope, key: &str) -> bool {
        self.masked.contains(&(scope, key.into()))
    }

    /// An already observed old key may still represent a different command.
    pub fn migrate_key(&mut self, scope: MenuScope, old: &str, new: &str) {
        if !self.index.contains_key(&(scope, old.into()))
            && self.current.migrate_key(scope, old, new)
        {
            self.masked = self.current.masked();
        }
    }

    pub fn observe(&mut self, entries: &[MenuEntry], visit: &mut MenuVisit) {
        for entry in entries {
            let key = (entry.scope, entry.key.clone());
            if let Some(&i) = self.index.get(&key) {
                self.observed[i].clone_from(entry);
                visit.order.push(i);
            } else if self.observed.len() < MAX_OBSERVED || self.masked.contains(&key) {
                visit.order.push(self.observed.len());
                self.index.insert(key, self.observed.len());
                self.observed.push(entry.clone());
            }
        }
    }

    /// Show the owning popup first. A tray open has no visit. The host
    /// supplies its known defaults, including commands not yet observed.
    pub fn directory(
        &self,
        visit: Option<&MenuVisit>,
        defaults: impl IntoIterator<Item = MenuEntry>,
    ) -> Directory {
        let initial = visit.and_then(|v| v.scope);
        let mut entries = Vec::new();
        let mut seen = vec![false; self.observed.len()];
        let observed = self
            .observed
            .iter()
            .map(|e| e.scope)
            .collect::<BTreeSet<_>>();
        // Lead with this exact popup, including its filtered items, before
        // previously encountered commands from other objects of that kind.
        for i in visit
            .into_iter()
            .flat_map(|v| v.order.iter().copied())
            .chain(0..self.observed.len())
        {
            if let Some(was_seen) = seen.get_mut(i)
                && !std::mem::replace(was_seen, true)
            {
                entries.push(self.observed[i].clone());
            }
        }
        let mut unknown = self.current.hidden.clone();
        unknown.retain(|key| !self.index.contains_key(key) && !organization::folder_key(&key.1));
        for entry in defaults {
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
    }
}

pub struct Directory {
    pub initial: Option<MenuScope>,
    pub entries: Vec<MenuEntry>,
    pub observed: BTreeSet<MenuScope>,
    pub unknown: BTreeSet<(MenuScope, String)>,
}

impl Directory {
    pub fn roots(&self, scope: MenuScope) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| e.scope == scope && e.trail.is_empty())
            .map(|e| e.key.clone())
            .collect()
    }
}

#[test]
fn known_and_masked_commands_remain_editable_at_the_observation_limit() {
    let entry = |i| MenuEntry {
        scope: MenuScope::File,
        key: format!("k{i:016x}"),
        label: format!("item {i}"),
        trail: vec![],
        origin: Default::default(),
    };
    let hidden = entry(MAX_OBSERVED + 1);
    let mut catalog = Catalog::new(Preferences {
        hidden: [(hidden.scope, hidden.key.clone())].into(),
        ..Default::default()
    });
    let mut visit = MenuVisit::default();
    visit.begin(MenuScope::File);
    for i in 0..MAX_OBSERVED {
        catalog.observe(&[entry(i)], &mut visit);
    }
    let mut changed = entry(5);
    changed.label = "updated".into();
    visit.begin(MenuScope::File);
    catalog.observe(
        &[
            entry(MAX_OBSERVED),
            hidden.clone(),
            changed.clone(),
            hidden.clone(),
        ],
        &mut visit,
    );
    let directory = catalog.directory(Some(&visit), []);
    assert_eq!(directory.entries.len(), MAX_OBSERVED + 1);
    assert_eq!(&directory.entries[..2], &[hidden, changed]);
    assert!(directory.unknown.is_empty());
    assert_eq!(catalog.directory(None, []).entries[0], entry(0));
}
