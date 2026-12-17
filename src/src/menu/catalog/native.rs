//! Filter only this session's HMENU. Dynamic children are seen *after*
//! their own WM_INITMENUPOPUP. Never walk or initialize unrelated handlers.
use super::*;
use crate::settings::MenuScope;
use desktop_settings::organization::MAX_NATIVE_DEPTH;
use std::collections::{HashMap, HashSet};
use visibility::{Path, Survivors};

#[derive(Default)]
struct Branch {
    path: Path,
    survivors: Survivors,
    visible: HashSet<u32>,
}

pub(in crate::menu) struct Filter {
    scope: MenuScope,
    context: IContextMenu,
    count: u32,
    group: HMENU,
    pub(in crate::menu) submenu: Option<desktop_submenu::Submenu>,
    root: HMENU,
    added: HashMap<u32, &'static str>,
    branches: HashMap<usize, Branch>,
    removed: Vec<HMENU>,
    blocked: HashSet<u32>,
}

impl Drop for Filter {
    fn drop(&mut self) {
        // A provider can reattach a removed submenu, even on UNINIT. In
        // that case the root owns it again. Never destroy a live branch.
        if !self.removed.is_empty()
            && let Ok(attached) = layout::attached_menus(self.root)
        {
            for &menu in &self.removed {
                if !attached.contains(&(menu.0 as usize)) {
                    drop(Popup(menu));
                }
            }
        }
    }
}

impl Filter {
    pub(in crate::menu) fn new(
        req: &Request<'_>,
        shell: &Native,
        group: HMENU,
        controls: &files::Session,
        policy: &files::Policy,
    ) -> Self {
        let added = policy
            .choices
            .iter()
            .filter_map(|&(cmd, _)| {
                controls
                    .id(cmd)
                    .filter(|&id| id > LAST)
                    .map(|id| (id, cmd.tag()))
            })
            .collect();
        let root = shell.popup.0;
        Self {
            scope: visibility::scope(req.items),
            context: shell.context.clone(),
            count: shell.count,
            group,
            submenu: None,
            root,
            added,
            branches: HashMap::from([(
                root.0 as usize,
                Branch {
                    path: Path::root(req.items),
                    ..Default::default()
                },
            )]),
            removed: Vec::new(),
            blocked: HashSet::new(),
        }
    }

    pub(in crate::menu) fn allowed(&self, id: u32) -> bool {
        !self.blocked.contains(&id) && layout::root_leaf(self.root, id).is_ok()
    }

    pub(in crate::menu) fn init(&mut self, menu: HMENU) -> AppResult<()> {
        let handle = menu.0 as usize;
        let Some(branch) = self.branches.get(&handle) else {
            return Ok(());
        };
        let path = branch.path.clone();
        if path.trail.len() >= MAX_NATIVE_DEPTH {
            return Ok(());
        }
        let mut items = level(menu, &self.context, self.count)?;
        // Validate and bound the live tree, not the number of times the
        // user has moved through the same popup.
        let attached = layout::attached_menus(self.root)?;
        self.removed.retain(|h| !attached.contains(&(h.0 as usize)));
        self.branches.retain(|h, _| attached.contains(h));
        let Some(branch) = self.branches.get_mut(&handle) else {
            return Ok(());
        };
        if menu == self.root {
            for item in &mut items {
                if item.child == self.group
                    || self.submenu.is_some_and(|s| s.owns(item.child.0 as usize))
                {
                    item.name.clear();
                } else if let Some(verb) = self.added.get(&item.id) {
                    item.raw = Some(visibility::file_verb(verb).into());
                }
            }
        }
        let descriptions =
            visibility::describe(self.scope, &path, &items, Some(&mut branch.survivors));
        visibility::observe(&descriptions);
        // Only a newly visible leaf can reclaim an old hidden ID. A visible
        // alias of a hidden row stays ambiguous on repeated expansion.
        let visible: HashSet<_> = items
            .iter()
            .zip(&descriptions)
            .filter(|(item, entry)| {
                !item.separator
                    && item.child.is_invalid()
                    && !entry.as_ref().is_some_and(visibility::hidden)
            })
            .map(|(item, _)| item.id)
            .collect();
        for id in visible.difference(&branch.visible) {
            self.blocked.remove(id);
        }
        branch.visible = visible;
        let mut remove = vec![];
        let mut seen_item = false;
        let mut pending = None;
        for (pos, (item, entry)) in items.iter().zip(&descriptions).enumerate() {
            let pos = pos as u32;
            if item.separator && layout::plain_separator(menu, pos as i32) {
                if !seen_item || pending.is_some() {
                    remove.push(pos);
                } else {
                    pending = Some(pos);
                }
            } else if entry.as_ref().is_some_and(visibility::hidden) {
                remove.push(pos);
                if item.child.is_invalid() {
                    self.blocked.insert(item.id);
                } else {
                    self.blocked.extend(layout::ids(item.child)?);
                }
            } else {
                seen_item = true;
                pending = None;
                if !item.child.is_invalid()
                    && let Some(entry) = entry
                {
                    let child = self.branches.entry(item.child.0 as usize).or_default();
                    if child.path.key != entry.key {
                        *child = Branch {
                            path: path.child(entry),
                            ..Default::default()
                        };
                    }
                }
            }
        }
        if let Some(pos) = pending {
            remove.push(pos);
        }
        if remove.is_empty() {
            return Ok(());
        }
        remove.sort_unstable();
        for pos in remove.into_iter().rev() {
            let current = Entry::read(menu, pos, self.count)?;
            let old = &items[pos as usize];
            if current.id != old.id
                || current.child != old.child
                || current.data != old.data
                || current.separator != old.separator
                || old.child == self.group
            {
                return Err("原生菜单结构已改变，停止过滤".into());
            }
            unsafe { RemoveMenu(menu, pos, MF_BYPOSITION) }.map_err(error)?;
            if !old.child.is_invalid() {
                self.removed.push(old.child);
            }
        }
        Ok(())
    }
}
