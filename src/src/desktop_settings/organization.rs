//! A layout records stable identities, not a snapshot of a particular popup.
//! Never discard absent commands on edit; never synthesize them on display.
use super::*;
use std::collections::BTreeMap;

/// A native leaf may have 1..MAX_NATIVE_DEPTH opaque ancestor keys. This
/// provider traversal limit is independent of user-created folder depth.
pub const MAX_NATIVE_DEPTH: usize = 12;
pub const MAX_DEPTH: usize = 8;
pub const MAX_FOLDERS: usize = 256;
pub const MAX_FOLDER_NAME_UNITS: usize = 48;
const MISSING: &str = "找不到菜单项或文件夹";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Organization {
    pub(super) trees: BTreeMap<MenuScope, Vec<MenuNode>>,
    pub(super) rules: rules::Rules,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuNode {
    Item(String),
    Child {
        key: String,
        parents: Vec<String>,
    },
    Folder {
        key: String,
        name: String,
        children: Vec<MenuNode>,
    },
}

impl MenuNode {
    pub fn key(&self) -> &str {
        match self {
            Self::Item(key) | Self::Child { key, .. } | Self::Folder { key, .. } => key,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum View {
    Edit,  // Carry unavailable items through the edit.
    Tree,  // Show only known items but include empty folders.
    Popup, // Hide unchecked items and prune empty folders.
}

pub(super) fn folder_name(name: &str) -> AppResult<&str> {
    let name = name.trim();
    if name.is_empty()
        || name.encode_utf16().count() > MAX_FOLDER_NAME_UNITS
        || name.chars().any(char::is_control)
        || name.contains(['/', '\\'])
    {
        return Err(format!(
            "请使用 1 到 {MAX_FOLDER_NAME_UNITS} 个字符的文件夹名称，不含换行或斜杠"
        ));
    }
    Ok(name)
}

pub(super) fn locate<'a>(
    nodes: &'a mut Vec<MenuNode>,
    key: &str,
) -> Option<(&'a mut Vec<MenuNode>, usize)> {
    if let Some(index) = nodes.iter().position(|n| n.key() == key) {
        return Some((nodes, index));
    }
    for node in nodes {
        if let MenuNode::Folder { children, .. } = node
            && let Some(found) = locate(children, key)
        {
            return Some(found);
        }
    }
    None
}

fn depth(nodes: &[MenuNode]) -> usize {
    nodes
        .iter()
        .filter_map(|n| match n {
            MenuNode::Folder { children, .. } => Some(1 + depth(children)),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

fn fresh(nodes: &[MenuNode]) -> AppResult<String> {
    fn ids<'a>(nodes: &'a [MenuNode], used: &mut BTreeSet<&'a str>) {
        for node in nodes {
            if let MenuNode::Folder { key, children, .. } = node {
                used.insert(key);
                ids(children, used);
            }
        }
    }
    let mut used = BTreeSet::new();
    ids(nodes, &mut used);
    (1..=MAX_FOLDERS)
        .map(|i| format!("g{i:04x}"))
        .find(|key| !used.contains(key.as_str()))
        .filter(|_| used.len() < MAX_FOLDERS)
        .ok_or_else(|| "此菜单的文件夹数量已达上限".into())
}

pub(super) fn place(
    nodes: &mut Vec<MenuNode>,
    node: MenuNode,
    parent: Option<&str>,
    before: Option<&str>,
) -> AppResult<()> {
    let dest = if let Some(group) = parent {
        let (siblings, i) = locate(nodes, group).ok_or("不能移入自身、子文件夹或不存在的文件夹")?;
        let MenuNode::Folder { children, .. } = &mut siblings[i] else {
            return Err("只能移入自建文件夹".into());
        };
        children
    } else {
        &mut *nodes
    };
    let index = match before {
        None => dest.len(),
        Some(key) => dest.iter().position(|n| n.key() == key).ok_or(MISSING)?,
    };
    dest.insert(index, node);
    if depth(nodes) > MAX_DEPTH {
        return Err(format!("文件夹最多嵌套 {MAX_DEPTH} 层"));
    }
    Ok(())
}

pub(super) fn folder_key(key: &str) -> bool {
    key.len() == 5 && key.starts_with('g') && key[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl Preferences {
    // A preference migration changes neither command identity nor the
    // user's chosen order. Never merge unrelated already-known placements.
    pub(super) fn migrate_key(&mut self, scope: MenuScope, old: &str, new: &str) -> bool {
        let mut changed = false;
        if let Some(nodes) = self.organization.trees.get_mut(&scope)
            && locate(nodes, new).is_none()
            && let Some((siblings, i)) = locate(nodes, old)
            && let MenuNode::Item(key) = &mut siblings[i]
        {
            *key = new.into();
            changed = true;
        }
        if self.hidden.remove(&(scope, old.into())) {
            self.hidden.insert((scope, new.into()));
            changed = true;
        }
        changed
    }

    pub fn split_history(&mut self, keys: impl IntoIterator<Item = (String, String, String)>) {
        let scope = MenuScope::Desktop;
        for (legacy, file, layout) in keys {
            // A v1 explicit hide applied to both commands. A placement
            // (including an inherited mask) belongs to the file command.
            if self.hidden.contains(&(scope, legacy.clone())) {
                self.hidden.insert((scope, layout));
            }
            self.migrate_key(scope, &legacy, &file);
        }
    }

    /// Only loose commands participate. Preserve the first command's position
    /// and never appropriate a user's existing folder, even a namesake.
    pub fn auto_group(&mut self, scope: MenuScope, entries: &[MenuEntry]) -> AppResult<usize> {
        let entries = entries
            .iter()
            .filter(|e| e.scope == scope && e.trail.is_empty() && e.persistent());
        let roots: Vec<_> = entries.clone().map(|e| e.key.clone()).collect();
        let labels: BTreeMap<_, _> = entries
            .filter_map(|e| grouping::product(&e.label).map(|b| (e.key.as_str(), b)))
            .collect();
        let mut nodes = self.project(scope, &roots, View::Edit);
        let mut groups = BTreeMap::<_, Vec<String>>::new();
        for node in &nodes {
            if let MenuNode::Item(k) = node
                && let Some(&name) = labels.get(k.as_str())
            {
                groups.entry(name).or_default().push(k.clone());
            }
        }
        let mut count = 0;
        for (name, members) in groups {
            if members.len() < 2 || nodes.iter().any(|node| {
                matches!(node, MenuNode::Folder { name: other, .. } if name.eq_ignore_ascii_case(other))
            }) {
                continue;
            }
            let key = fresh(&nodes)?;
            let i = nodes
                .iter()
                .position(|n| n.key() == members[0])
                .ok_or(MISSING)?;
            nodes.retain(|node| labels.get(node.key()) != Some(&name));
            nodes.insert(
                i,
                MenuNode::Folder {
                    key,
                    name: name.into(),
                    children: members.into_iter().map(MenuNode::Item).collect(),
                },
            );
            count += 1;
        }
        if count != 0 {
            self.organization.trees.insert(scope, nodes);
        }
        Ok(count)
    }

    pub fn create_folder(
        &mut self,
        scope: MenuScope,
        roots: &[String],
        parent: Option<&str>,
        name: &str,
    ) -> AppResult<String> {
        let mut nodes = self.project(scope, roots, View::Edit);
        let key = fresh(&nodes)?;
        let folder = MenuNode::Folder {
            key: key.clone(),
            name: folder_name(name)?.into(),
            children: vec![],
        };
        place(&mut nodes, folder, parent, None)?;
        self.organization.trees.insert(scope, nodes);
        Ok(key)
    }

    pub fn move_node(
        &mut self,
        scope: MenuScope,
        roots: &[String],
        key: &str,
        parent: Option<&str>,
        before: Option<&str>,
    ) -> AppResult<()> {
        let mut nodes = self.project(scope, roots, View::Edit);
        let (siblings, i) = locate(&mut nodes, key).ok_or(MISSING)?;
        if matches!(&siblings[i], MenuNode::Child { .. })
            || matches!(&siblings[i], MenuNode::Item(k) if !roots.contains(k) && self.user_action(scope,k).is_none())
        {
            return Err(MISSING.into());
        }
        let moving = siblings.remove(i);
        place(&mut nodes, moving, parent, before)?;
        self.organization.trees.insert(scope, nodes);
        Ok(())
    }

    /// A native leaf has exactly one override, never a new top-level item.
    /// Removing the override returns it to the provider's original position.
    pub fn move_child(
        &mut self,
        entry: &MenuEntry,
        parent: Option<&str>,
        before: Option<&str>,
    ) -> AppResult<()> {
        let MenuOrigin::Leaf(parents) = &entry.origin else {
            return Err(MISSING.into());
        };
        let mut nodes = self
            .organization
            .trees
            .get(&entry.scope)
            .cloned()
            .ok_or(MISSING)?;
        if let Some((siblings, i)) = locate(&mut nodes, &entry.key) {
            if !matches!(&siblings[i], MenuNode::Child { parents: old, .. } if old == parents) {
                return Err(MISSING.into());
            }
            siblings.remove(i);
        }
        if parent.is_some() {
            let node = MenuNode::Child {
                key: entry.key.clone(),
                parents: parents.clone(),
            };
            place(&mut nodes, node, parent, before)?;
        }
        self.organization.trees.insert(entry.scope, nodes);
        Ok(())
    }

    pub fn rename_folder(&mut self, scope: MenuScope, key: &str, name: &str) -> AppResult<()> {
        let nodes = self.organization.trees.get_mut(&scope).ok_or(MISSING)?;
        let (siblings, i) = locate(nodes, key).ok_or(MISSING)?;
        let MenuNode::Folder { name: label, .. } = &mut siblings[i] else {
            return Err(MISSING.into());
        };
        *label = folder_name(name)?.into();
        Ok(())
    }

    pub fn dissolve_folder(&mut self, scope: MenuScope, key: &str) -> AppResult<()> {
        let nodes = self.organization.trees.get_mut(&scope).ok_or(MISSING)?;
        let root = nodes.iter().any(|n| n.key() == key);
        let (siblings, i) = locate(nodes, key).ok_or(MISSING)?;
        let MenuNode::Folder { children, .. } = &mut siblings[i] else {
            return Err(MISSING.into());
        };
        let mut contents = std::mem::take(children);
        if root {
            contents.retain(|n| !matches!(n, MenuNode::Child { .. }));
        }
        siblings.splice(i..=i, contents);
        self.hidden.remove(&(scope, key.into()));
        if nodes.is_empty() {
            self.organization.trees.remove(&scope);
        }
        self.remove_rule(scope, key);
        Ok(())
    }

    pub fn reset_tree(&mut self, scope: MenuScope) {
        self.organization.trees.remove(&scope);
        if let Some(rules) = self.organization.rules.get_mut(&scope) {
            rules.retain(|key, _| codec::valid(key));
        }
        self.organization.rules.retain(|_, rules| !rules.is_empty());
        self.hidden
            .retain(|(s, key)| *s != scope || codec::valid(key));
    }

    pub fn has_tree(&self, scope: MenuScope) -> bool {
        self.organization.trees.contains_key(&scope)
    }

    pub(super) fn masked(&self) -> BTreeSet<(MenuScope, String)> {
        fn visit(
            scope: MenuScope,
            nodes: &[MenuNode],
            masked: &mut BTreeSet<(MenuScope, String)>,
            inherited: bool,
        ) {
            for node in nodes {
                if inherited {
                    masked.insert((scope, node.key().into()));
                }
                if let MenuNode::Folder { key, children, .. } = node {
                    visit(
                        scope,
                        children,
                        masked,
                        inherited || masked.contains(&(scope, key.clone())),
                    );
                }
            }
        }
        let mut masked = self.hidden.clone();
        for (&scope, nodes) in &self.organization.trees {
            visit(scope, nodes, &mut masked, false);
        }
        masked
    }

    pub fn arrangement(&self, scope: MenuScope, keys: &[String]) -> Option<Vec<MenuNode>> {
        if !self.has_tree(scope) {
            return None;
        }
        let nodes = self.project(scope, keys, View::Popup);
        if nodes.len() == keys.len()
            && nodes
                .iter()
                .zip(keys)
                .all(|(node, key)| matches!(node, MenuNode::Item(k) if k==key))
        {
            return None;
        }
        Some(nodes)
    }

    pub fn tree(&self, scope: MenuScope, roots: &[String]) -> Vec<MenuNode> {
        self.project(scope, roots, View::Tree)
    }

    pub(super) fn project(&self, scope: MenuScope, roots: &[String], view: View) -> Vec<MenuNode> {
        fn select(
            nodes: &[MenuNode],
            remaining: &mut BTreeSet<&str>,
            visible: &impl Fn(&str) -> bool,
            view: View,
        ) -> Vec<MenuNode> {
            let mut result = Vec::new();
            for node in nodes {
                match node {
                    MenuNode::Child { key, .. } => {
                        if visible(key) {
                            result.push(node.clone());
                        }
                    }
                    MenuNode::Item(key) => {
                        if (remaining.remove(key.as_str()) || view == View::Edit) && visible(key) {
                            result.push(node.clone());
                        }
                    }
                    MenuNode::Folder {
                        key,
                        name,
                        children,
                    } => {
                        // Consume even a hidden folder's children, so they
                        // cannot reappear as new root commands below.
                        let children = select(children, remaining, visible, view);
                        if visible(key) && (view != View::Popup || !children.is_empty()) {
                            result.push(MenuNode::Folder {
                                key: key.clone(),
                                name: name.clone(),
                                children,
                            });
                        }
                    }
                }
            }
            result
        }
        let saved = self
            .organization
            .trees
            .get(&scope)
            .map_or(&[][..], Vec::as_slice);
        let visible =
            |key: &str| view != View::Popup || !self.hidden.contains(&(scope, key.into()));
        let mut remaining: BTreeSet<_> = roots.iter().map(String::as_str).collect();
        if let Some(rules) = self.organization.rules.get(&scope) {
            remaining.extend(
                rules
                    .iter()
                    .filter(|(_, rule)| rule.action.is_some())
                    .map(|(key, _)| key.as_str()),
            );
        }
        let mut nodes = select(saved, &mut remaining, &visible, view);
        for k in roots {
            if remaining.remove(k.as_str()) && visible(k) {
                nodes.push(MenuNode::Item(k.clone()));
            }
        }
        nodes
    }
}
