//! Rows for the menu settings editor. Only (scope, key) survives a rebuild.
//! Parents precede their children, but observations across popups interleave
//! native siblings. Filtering must not renumber rows or change move targets.
use crate::{MenuEntry, MenuNode, MenuOrigin, MenuScope, Preferences, catalog::Directory};
use std::collections::{BTreeMap, BTreeSet};

mod movement;
pub use movement::{Destination, DropMark, DropSite, MovePlan, Step, Target};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Command,
    // Provider subgroups and unidentified commands can only be hidden.
    NativeChild,
    Management,
    NativeLeaf,
    Collected,
}

impl Kind {
    pub fn native(self) -> bool {
        matches!(
            self,
            Self::NativeChild | Self::NativeLeaf | Self::Management
        )
    }

    pub fn fixed(self) -> bool {
        matches!(self, Self::NativeChild | Self::Management)
    }

    pub fn leaf(self) -> bool {
        matches!(self, Self::NativeLeaf | Self::Collected)
    }
}

#[derive(Debug)]
pub struct Row {
    pub key: String,
    pub label: String,
    pub parent: Option<usize>,
    pub kind: Kind,
    origin: Option<String>,
    /// Search inclusion is independent of menu visibility.
    pub displayed: bool,
    pub expanded: bool,
    /// Explicit preference, retained even when a parent is unchecked.
    pub hidden: bool,
    pub masked: bool,
}

impl Row {
    fn new(key: String, label: String, parent: Option<usize>, kind: Kind) -> Self {
        Self {
            key,
            label,
            parent,
            kind,
            origin: None,
            displayed: false,
            expanded: false,
            hidden: false,
            masked: false,
        }
    }

    pub fn checked(&self) -> bool {
        !self.hidden && !self.masked
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    pub scope: MenuScope,
    pub unknown: usize,
    pub empty: bool,
}

#[derive(Default)]
pub struct Tree {
    rows: Vec<Row>,
    pub notice: Option<Notice>,
}

impl Tree {
    pub fn project(
        directory: &Directory,
        draft: &Preferences,
        scope: MenuScope,
        query: &str,
        expanded: &BTreeMap<String, bool>,
    ) -> Self {
        let nodes = draft.tree(scope, &directory.roots(scope));
        let mut rows = project_rows(&directory.entries, draft, scope, nodes);
        let query = query.trim().to_lowercase();
        for i in 0..rows.len() {
            let (parents, rest) = rows.split_at_mut(i);
            let row = &mut rest[0];
            let parent = row.parent.map(|p| &parents[p]);
            if let Some(name) = draft.menu_name(scope, &row.key) {
                row.label = name.into();
            }
            row.hidden = draft.hidden.contains(&(scope, row.key.clone()));
            row.masked = parent.is_some_and(|p| !p.checked());
            row.displayed = query.is_empty()
                || parent.is_some_and(|p| p.displayed)
                || row.label.to_lowercase().contains(&query);
            row.expanded = !query.is_empty()
                || expanded
                    .get(&row.key)
                    .copied()
                    .unwrap_or(row.kind == Kind::Folder);
        }
        // A match includes its submenu, then its route (not its siblings).
        for i in (0..rows.len()).rev() {
            if rows[i].displayed
                && let Some(p) = rows[i].parent
            {
                rows[p].displayed = true;
            }
        }
        let empty = !rows.iter().any(|r| r.displayed);
        let unknown = draft
            .hidden
            .intersection(&directory.unknown)
            .filter(|(s, _)| *s == scope)
            .count();
        let notice =
            (empty || unknown > 0 || !directory.observed.contains(&scope)).then_some(Notice {
                scope,
                unknown,
                empty,
            });
        Self { rows, notice }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Reflect a checkbox edit without changing any descendant preference.
    /// Only displayed descendants whose mask changed need a control update.
    pub fn set_hidden(&mut self, index: usize, hidden: bool) -> Vec<usize> {
        let mut changed = Vec::new();
        let Some(row) = self.rows.get_mut(index).filter(|r| !r.masked) else {
            return changed;
        };
        row.hidden = hidden;
        for i in index + 1..self.rows.len() {
            let masked = self.rows[i].parent.is_some_and(|p| !self.rows[p].checked());
            let row = &mut self.rows[i];
            if row.masked != masked {
                row.masked = masked;
                if row.displayed {
                    changed.push(i);
                }
            }
        }
        changed
    }

    /// In-place renaming preserves the active search and caret until rebuild.
    pub fn renamed(&mut self, index: usize, name: &str) {
        if let Some(row) = self.rows.get_mut(index).filter(|r| r.kind == Kind::Folder) {
            row.label = name.trim().into();
        }
    }

    pub fn new_folder_name(&self, base: &str) -> String {
        (1..)
            .map(|n| {
                if n == 1 {
                    base.into()
                } else {
                    format!("{base} ({n})")
                }
            })
            .find(|name| {
                !self
                    .rows
                    .iter()
                    .any(|r| r.kind == Kind::Folder && r.label == *name)
            })
            .unwrap()
    }

    pub fn first_new_folder<'a>(&self, nodes: &'a [MenuNode]) -> Option<&'a str> {
        nodes
            .iter()
            .find(|n| {
                matches!(n, MenuNode::Folder { .. }) && !self.rows.iter().any(|r| r.key == n.key())
            })
            .map(MenuNode::key)
    }

    pub fn first_child(&self, index: usize) -> Option<&str> {
        self.rows
            .iter()
            .find(|r| r.parent == Some(index))
            .map(|r| r.key.as_str())
    }
}

fn project_rows(
    entries: &[MenuEntry],
    draft: &Preferences,
    scope: MenuScope,
    nodes: Vec<MenuNode>,
) -> Vec<Row> {
    fn append(
        out: &mut Vec<Row>,
        draft: &Preferences,
        scope: MenuScope,
        parent: Option<usize>,
        nodes: Vec<MenuNode>,
        native: &BTreeMap<&str, &MenuEntry>,
        paths: &mut BTreeMap<Vec<String>, usize>,
    ) {
        for node in nodes {
            let i = out.len();
            match node {
                MenuNode::Folder {
                    key,
                    name,
                    children,
                } => {
                    out.push(Row::new(key, name, parent, Kind::Folder));
                    append(out, draft, scope, Some(i), children, native, paths);
                }
                MenuNode::Item(key) => {
                    if draft.user_action(scope, &key).is_some() {
                        out.push(Row::new(key, "分隔线".into(), parent, Kind::Command));
                    } else if let Some(e) = native.get(key.as_str()).filter(|e| e.trail.is_empty())
                    {
                        paths.insert(vec![e.label.clone()], i);
                        out.push(Row::new(key, e.label.clone(), parent, Kind::Command));
                    }
                }
                MenuNode::Child { key, parents } => {
                    if let Some(e) = native.get(key.as_str())
                        && matches!(&e.origin, MenuOrigin::Leaf(path) if *path == parents)
                    {
                        let mut row = Row::new(key, e.label.clone(), parent, Kind::Collected);
                        row.origin = parents.last().cloned();
                        out.push(row);
                    }
                }
            }
        }
    }
    // Graft the original dynamic submenus back onto their root. Folder
    // names are never part of the provider's path or command identity.
    let current = entries
        .iter()
        .filter(|e| e.scope == scope && e.persistent());
    let native = current.clone().map(|e| (e.key.as_str(), e)).collect();
    let mut paths = BTreeMap::new();
    let mut out = Vec::new();
    append(&mut out, draft, scope, None, nodes, &native, &mut paths);
    let collected: BTreeSet<_> = out
        .iter()
        .filter(|r| r.kind == Kind::Collected)
        .map(|r| r.key.clone())
        .collect();
    for e in current.filter(|e| !e.trail.is_empty()) {
        if collected.contains(&e.key) {
            continue;
        }
        if e.origin == MenuOrigin::Management {
            out.push(Row::new(
                e.key.clone(),
                format!("{}  ›  {}", e.trail.join("  ›  "), e.label),
                None,
                Kind::Management,
            ));
            continue;
        }
        let (parent, kind) = if let MenuOrigin::Leaf(keys) = &e.origin {
            let parent = keys
                .last()
                .and_then(|k| out.iter().position(|r| r.key == *k));
            (parent, Kind::NativeLeaf)
        } else {
            (paths.get(&e.trail).copied(), Kind::NativeChild)
        };
        let mut path = e.trail.clone();
        path.push(e.label.clone());
        let label = if parent.is_none() {
            path.join("  ›  ")
        } else {
            e.label.clone()
        };
        paths.insert(path, out.len());
        out.push(Row::new(e.key.clone(), label, parent, kind));
    }
    out
}
