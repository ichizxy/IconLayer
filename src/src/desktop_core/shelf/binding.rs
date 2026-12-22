//! A stable object may have several names (hard links). Keep uncollected
//! siblings as identity evidence, never as hidden or actionable desktop items.
use super::*;
use crate::model::LayoutItem;
use std::collections::{HashMap, HashSet};

const UNKNOWN: &str = "无法确认所选项目的身份，请刷新后重试";

/// A presentation edit must not undo identity evidence learned on later scans.
/// Only changes to membership or item order need a snapshot of object keys.
pub struct Checkpoint {
    before: Workspace,
    keep_members: bool,
}

impl Checkpoint {
    pub fn new(before: &Workspace, after: &Workspace) -> Self {
        fn assignments(ws: &Workspace) -> HashMap<TabId, &[ObjectKey]> {
            ws.panels
                .iter()
                .flat_map(|p| &p.tabs)
                .filter(|tab| !tab.members.is_empty())
                .map(|tab| (tab.id, tab.members.as_slice()))
                .collect()
        }
        let keep_members = assignments(before) == assignments(after);
        let mut before = before.clone();
        if keep_members {
            before.peers.clear();
            for tab in before.panels.iter_mut().flat_map(|p| &mut p.tabs) {
                tab.members = Vec::new();
            }
        }
        Self {
            before,
            keep_members,
        }
    }

    pub fn restore(&self, current: Workspace) -> Workspace {
        let mut restored = self.before.clone();
        restored.display.reserved = current.display.reserved;
        if self.keep_members {
            let mut members: HashMap<_, _> = current
                .panels
                .into_iter()
                .flat_map(|p| p.tabs)
                .filter(|t| !t.members.is_empty())
                .map(|t| (t.id, t.members))
                .collect();
            for tab in restored.panels.iter_mut().flat_map(|p| &mut p.tabs) {
                tab.members = members.remove(&tab.id).unwrap_or_default();
            }
            restored.peers = current.peers;
        }
        restored
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    owners: Vec<TabId>,
    visible: HashMap<TabId, Vec<usize>>,
}

impl Bindings {
    /// Includes inactive/collapsed pages. Only *resolved* items leave the desktop.
    pub fn owner(&self, index: usize) -> Option<TabId> {
        self.owners.get(index).copied().filter(|id| *id != 0)
    }

    pub fn indices(&self, tab: TabId) -> &[usize] {
        self.visible.get(&tab).map_or(&[], Vec::as_slice)
    }
}

pub(super) fn valid(key: &ObjectKey) -> bool {
    !key.identity.is_empty()
        && key.identity.len() <= u16::MAX as usize
        && key.leaf.len() <= u16::MAX as usize
}

fn key(row: &LayoutItem) -> Option<&ObjectKey> {
    row.key.as_ref().filter(|k| valid(k))
}

// A duplicate exact name must not arbitrarily bind to the first row.
struct Matches<'a> {
    exact: HashMap<&'a ObjectKey, Option<usize>>,
    renamed: HashMap<&'a [u8], usize>,
}

impl<'a> Matches<'a> {
    fn new(ws: &Workspace, items: &'a [LayoutItem]) -> Self {
        let mut old: HashSet<_> = ws.members().chain(&ws.peers).collect();
        let mut exact = HashMap::new();
        let mut fresh = HashMap::new();
        let mut unreadable = HashMap::new();
        for (i, row) in items.iter().enumerate() {
            if let Some(missing) = &row.unresolved_leaf {
                unreadable
                    .entry(&missing.leaf)
                    .or_insert_with(Vec::new)
                    .push(missing.parent_prefix.as_deref());
            }
            let Some(current) = key(row) else { continue };
            exact
                .entry(current)
                .and_modify(|v| *v = None)
                .or_insert(Some(i));
            if !old.remove(current) {
                fresh
                    .entry(current.identity.as_slice())
                    .and_modify(|v| *v = None)
                    .or_insert(Some(i));
            }
        }
        let mut renamed = HashMap::new();
        // Only a single unmatched old and new name can represent a rename.
        // An unreadable old name is a reservation, not a rename candidate.
        for previous in old {
            let id = previous.identity.as_slice();
            let Some((identity, Some(i))) = fresh.remove_entry(id) else {
                renamed.remove(id);
                continue;
            };
            let pending = unreadable.get(&previous.leaf).is_some_and(|prefixes| {
                prefixes
                    .iter()
                    .any(|prefix| prefix.is_none_or(|p| id.starts_with(p)))
            });
            if !pending && key(&items[i]).is_some_and(|k| exact[k].is_some()) {
                renamed.insert(identity, i);
            }
        }
        Self { exact, renamed }
    }

    fn get(&self, key: &ObjectKey) -> Option<usize> {
        self.exact
            .get(key)
            .copied()
            .unwrap_or_else(|| self.renamed.get(key.identity.as_slice()).copied())
    }
}

impl Workspace {
    pub(super) fn members(&self) -> impl Iterator<Item = &ObjectKey> {
        self.panels
            .iter()
            .flat_map(|p| &p.tabs)
            .flat_map(|t| &t.members)
    }

    // Removing a tab restores items to the desktop. Keep their names only
    // when another member of the same identity still needs disambiguation.
    pub(super) fn release(&mut self, removed: impl IntoIterator<Item = ObjectKey>) {
        let retained: HashSet<_> = self
            .panels
            .iter()
            .flat_map(|p| &p.tabs)
            .flat_map(|t| &t.members)
            .map(|k| &k.identity)
            .collect();
        self.peers.retain(|k| retained.contains(&k.identity));
        self.peers.extend(
            removed
                .into_iter()
                .filter(|k| retained.contains(&k.identity)),
        );
    }

    fn project(&self, matches: &Matches<'_>, count: usize) -> Bindings {
        let mut result = Bindings {
            owners: vec![0; count],
            ..Bindings::default()
        };
        for tab in self.panels.iter().flat_map(|p| &p.tabs) {
            for item in &tab.members {
                if let Some(index) = matches.get(item) {
                    result.visible.entry(tab.id).or_default().push(index);
                    result.owners[index] = tab.id;
                }
            }
        }
        result
    }

    /// Project a listing without committing rename evidence. Use refresh
    /// when the listing becomes the new baseline.
    pub fn bind(&self, items: &[LayoutItem]) -> Bindings {
        if self.members().next().is_none() {
            return Bindings::default();
        }
        self.project(&Matches::new(self, items), items.len())
    }

    /// Re-anchor unambiguous renames in memory. Missing and ambiguous members
    /// keep their places in the sequence; nothing is written on a rescan.
    pub fn refresh(&mut self, items: &[LayoutItem]) -> Bindings {
        if self.members().next().is_none() {
            return Bindings::default();
        }
        let matches = Matches::new(self, items);
        let bound = self.project(&matches, items.len());
        self.reanchor(items, &matches);
        bound
    }

    fn reanchor(&mut self, items: &[LayoutItem], matches: &Matches<'_>) {
        let renamed = |old: &ObjectKey| {
            let row = &items[matches.get(old)?];
            key(row).filter(|current| *current != old)
        };
        if !matches.renamed.is_empty() {
            for k in self
                .panels
                .iter_mut()
                .flat_map(|p| &mut p.tabs)
                .flat_map(|t| &mut t.members)
            {
                if let Some(next) = renamed(k) {
                    k.clone_from(next);
                }
            }
            self.peers = std::mem::take(&mut self.peers)
                .into_iter()
                .map(|k| renamed(&k).cloned().unwrap_or(k))
                .collect();
        }

        // Learn newly created links only when the existing members all match.
        // A temporary ambiguity must stay recoverable on the next listing.
        let mut known = HashMap::new();
        for k in self
            .panels
            .iter()
            .flat_map(|p| &p.tabs)
            .flat_map(|t| &t.members)
        {
            let confirmed = matches.get(k).is_some();
            *known.entry(&k.identity).or_insert(true) &= confirmed;
        }
        let assigned: HashSet<_> = self
            .panels
            .iter()
            .flat_map(|p| &p.tabs)
            .flat_map(|t| &t.members)
            .collect();
        self.peers.extend(
            items
                .iter()
                .filter_map(key)
                .filter(|k| known.get(&k.identity) == Some(&true) && !assigned.contains(k))
                .cloned(),
        );
    }

    /// Multi-select operations are all-or-nothing and preserve the supplied order.
    /// "at" is a gap in the destination's *visible*, pre-drag list.
    pub fn move_items(
        &mut self,
        items: &[LayoutItem],
        ids: &[usize],
        to: Option<TabId>,
        at: usize,
    ) -> AppResult<()> {
        let target = to.map(|tab| self.location(tab)).transpose()?;
        if ids.is_empty() {
            return Ok(());
        }
        let matches = Matches::new(self, items);
        let mut selected = HashSet::new();
        let mut moving = Vec::new();
        for &i in ids {
            let current = items.get(i).and_then(key).ok_or(UNKNOWN)?;
            if matches.exact.get(current) != Some(&Some(i)) || !selected.insert(current) {
                return Err(UNKNOWN.into());
            }
            moving.push(current.clone());
        }
        // Find the first stationary item after the gap, before removing any
        // rows. Dormant entries do not count toward a visible slot.
        let before = target.and_then(|(p, t)| {
            self.panels[p].tabs[t]
                .members
                .iter()
                .filter_map(|k| key(&items[matches.get(k)?]))
                .skip(at)
                .find(|k| !selected.contains(k))
        });
        self.reanchor(items, &matches);
        for tab in self.panels.iter_mut().flat_map(|p| &mut p.tabs) {
            tab.members.retain(|k| !selected.contains(k));
        }
        if let Some((p, t)) = target {
            let panel = &mut self.panels[p];
            let tab = &mut panel.tabs[t];
            let index = before
                .and_then(|next| tab.members.iter().position(|k| k == next))
                .unwrap_or(tab.members.len());
            tab.members.splice(index..index, moving);
            panel.active = tab.id;

            let identities: HashSet<_> = selected.iter().map(|k| &k.identity).collect();
            let assigned: HashSet<_> = self
                .panels
                .iter()
                .flat_map(|p| &p.tabs)
                .flat_map(|t| &t.members)
                .collect();
            self.peers.retain(|k| !selected.contains(k));
            self.peers.extend(
                items
                    .iter()
                    .filter_map(key)
                    .filter(|k| identities.contains(&k.identity) && !assigned.contains(k))
                    .cloned(),
            );
        } else {
            self.release(moving);
        }
        Ok(())
    }
}
