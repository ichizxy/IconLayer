//! Lazily project one popup at a time. All handles, offsets, command tokens
//! and menu bitmaps are borrowed from one query, never cached across clicks.
use super::*;
mod local;
use crate::settings::{self, MenuEntry, MenuOrigin, MenuScope};
use desktop_settings::organization::MAX_NATIVE_DEPTH;
use file_policy::menu::{self as file_menu, Provider as FileVerb};
pub(in crate::menu) use local::LocalGuard;
use std::collections::{HashMap, HashSet};
use visibility::{Path, hidden, standard};

#[derive(Clone)]
struct Link {
    parent: HMENU,
    pos: u32,
    item: Entry,
}

impl Link {
    fn live_index(&self, rows: &[Entry]) -> AppResult<usize> {
        let saved = &self.item;
        let mut matches = rows.iter().enumerate().filter(|(_, row)| {
            if saved.child.is_invalid() {
                row.id == saved.id
            } else {
                row.child == saved.child
            }
        });
        let (index, row) = matches.next().ok_or("原始菜单项已撤销")?;
        if matches.next().is_some()
            || row.id != saved.id
            || row.child != saved.child
            || row.raw != saved.raw
            || row.data != saved.data
            || !row.enabled
            || row.separator
            || row.special
        {
            return Err("原始菜单项不可用或绑定已改变".into());
        }
        Ok(index)
    }

    fn verify(&self, shell: &Native) -> AppResult<()> {
        let mut current = Entry::read(self.parent, self.pos, shell.count)?;
        current.identify(&shell.context);
        // GetCommandString may pump or replace a row. Confirm the actual
        // USER32 slot again after the callback, not just its return value.
        let mut after = Entry::read(self.parent, self.pos, shell.count)?;
        after.raw.clone_from(&current.raw);
        after.ansi = current.ansi;
        after.verb = current.verb;
        if self.item != current || after != current {
            return Err("菜单项已改变，请重新打开菜单".into());
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Branch {
    chain: Vec<Link>,
    path: Path,
}

impl Branch {
    fn verify(&self, shell: &Native) -> AppResult<()> {
        let mut menu = shell.popup.0;
        for link in &self.chain {
            if link.parent != menu || !link.item.enabled {
                return Err("菜单层级或可用状态已改变".into());
            }
            link.verify(shell)?;
            menu = link.item.child;
        }
        Ok(())
    }

    // Live provider identity excludes captions, bitmaps and menu positions.
    // Locate by the original child handle or leaf ID, never a matching label.
    fn live_position(&self, shell: &Native) -> AppResult<u32> {
        let mut parent = shell.popup.0;
        let mut pos = 0;
        for link in &self.chain {
            let saved = &link.item;
            if link.parent != parent || !saved.enabled {
                return Err("原始菜单层级或状态已改变".into());
            }
            let rows = level(parent, &shell.context, shell.count)?;
            pos = link.live_index(&rows)? as u32;
            parent = saved.child;
        }
        Ok(pos)
    }

    // An added sibling can invalidate uniqueness without changing any
    // original slot. Recheck the whole route, then the actual slots again.
    fn verify_collected(&self, shell: &Native, scope: MenuScope, live: bool) -> AppResult<()> {
        let mut path = self.path.root_path();
        for (link, key) in self.chain.iter().zip(&self.path.keys) {
            let rows = level(link.parent, &shell.context, shell.count)?;
            let entries = visibility::identify(scope, &path, &rows);
            let index = if live {
                link.live_index(&rows)?
            } else {
                link.pos as usize
            };
            let entry = entries
                .get(index)
                .and_then(Option::as_ref)
                .filter(|e| e.key == *key && e.origin != MenuOrigin::Fixed)
                .ok_or("收纳的菜单路径已改变或不再唯一")?;
            path = path.child(entry);
        }
        Ok(())
    }
}

#[derive(Clone)]
enum Page {
    Native(Branch),
    Folder {
        fixed: Vec<Row>,
        insertions: Vec<(usize, String)>,
    },
}

struct Pick {
    parents: Vec<String>,
    scope: MenuScope,
    row: Option<Row>,
}

#[derive(Default)]
pub(super) struct Projection {
    selection: Option<original::Selection>,
    local_pick: Option<(usize, u32)>,
    frames: Vec<Frame>,
    retired: HashSet<usize>,
    stale_pages: HashSet<usize>,
    pages: Vec<Page>,
    loaded: HashMap<usize, Vec<Row>>,
    branches: HashMap<String, usize>,
    picks: HashMap<String, Pick>,
    proofs: HashMap<usize, Branch>,
    opened: Vec<HMENU>,
    consumed: usize,
    provider: Option<Provider>,
    pub(super) icons: organization::Icons,
    pub(super) users: Vec<desktop_settings::UserAction>,
}

impl Projection {
    pub(super) fn collect(&mut self, scope: MenuScope, key: &str, parents: &[String]) -> bool {
        if !parents
            .first()
            .is_some_and(|k| self.branches.contains_key(k))
        {
            return false;
        }
        self.picks.insert(
            key.into(),
            Pick {
                parents: parents.to_vec(),
                scope,
                row: None,
            },
        );
        true
    }

    pub(super) fn defer(&mut self, folder: &mut Row, insertions: Vec<(usize, String)>) {
        if !insertions.is_empty() {
            folder.lazy = Some(self.pages.len());
            self.pages.push(Page::Folder {
                fixed: folder.children.clone(),
                insertions,
            });
        }
    }

    fn take_child(&mut self, entry: &MenuEntry, row: &Row) -> bool {
        if let Some(pick) = self.picks.get_mut(&entry.key)
            && let MenuOrigin::Leaf(parents) = &entry.origin
            && pick.parents == *parents
        {
            pick.row = Some(row.clone());
            true
        } else {
            false
        }
    }
}

// A displayed folder can open several source branches to collect leaves.
// Unwind the whole suffix, including those otherwise-invisible ancestors.
struct Frame {
    index: usize,
    opened: usize,
    commands: usize,
    pages: usize,
}

impl Projection {
    fn unwind(&mut self, depth: usize) {
        while self.opened.len() > depth {
            let menu = self.opened.pop().unwrap();
            if let Some(selection) = &self.selection {
                selection.closing(menu);
            }
            if let Some(provider) = &self.provider
                && unsafe { IsMenu(menu) }.as_bool()
            {
                provider.message(WM_UNINITMENUPOPUP, WPARAM(menu.0 as _), LPARAM(0));
            }
            if let Some(selection) = &self.selection {
                selection.closed(menu);
            }
        }
    }
}

impl Drop for Projection {
    fn drop(&mut self) {
        self.unwind(0);
    }
}

impl Catalog {
    pub(in crate::menu) fn session(
        req: &Request<'_>,
        shell: &Native,
        policy: &files::Policy,
    ) -> AppResult<Self> {
        Self::build(
            req,
            shell,
            policy,
            Some(original::Selection::new(shell, None)?),
        )
    }

    pub(in crate::menu) fn finish(
        mut self,
        shell: &Native,
        id: usize,
    ) -> AppResult<original::Pick> {
        if let Some((token, command)) = self.projection.local_pick {
            if id != token {
                return Err("菜单选择已失效".into());
            }
            self.projection.unwind(0);
            return self
                .projection
                .selection
                .take()
                .ok_or("缺少原始菜单会话")?
                .resolve(shell, command);
        }
        let choice = self.resolve(shell, id)?;
        let (parent, command) = match choice {
            Choice::Native { offset, .. } => {
                let link = self.projection.proofs[&id]
                    .chain
                    .last()
                    .ok_or("缺少命令路径")?;
                (link.parent, FIRST + offset)
            }
            Choice::User(index) => {
                let action = std::mem::take(&mut self.projection.users)
                    .into_iter()
                    .nth(index)
                    .ok_or("用户命令已失效")?;
                return Ok(original::Pick::User(action));
            }
            Choice::EmptyBin => (shell.popup.0, EMPTY_BIN),
            _ => return Ok(original::Pick::Host(choice)),
        };
        let selection = self
            .projection
            .selection
            .as_ref()
            .ok_or("缺少原始菜单会话")?;
        selection.projected(parent, command)?;
        self.projection.unwind(0);
        self.projection
            .selection
            .take()
            .unwrap()
            .resolve(shell, command)
    }

    pub(in crate::menu) fn close(&mut self, index: usize) -> AppResult<()> {
        let p = &mut self.projection;
        let Some(at) = p.frames.iter().position(|f| f.index == index) else {
            return Ok(());
        };
        let frame = p.frames.remove(at);
        p.loaded.remove(&index);
        for child in p.frames.drain(at..) {
            p.loaded.remove(&child.index);
        }
        p.retired.extend(frame.commands..self.choices.len());
        p.proofs.retain(|id, _| *id < frame.commands);
        p.stale_pages.extend(frame.pages..p.pages.len());
        p.branches.retain(|_, page| *page < frame.pages);
        for pick in p.picks.values_mut() {
            if pick
                .row
                .as_ref()
                .and_then(|row| row.command)
                .is_some_and(|id| id >= frame.commands)
            {
                pick.row = None;
            }
        }
        p.unwind(frame.opened);
        Ok(())
    }

    pub(in crate::menu) fn new(
        req: &Request<'_>,
        shell: &Native,
        policy: &files::Policy,
    ) -> AppResult<Self> {
        Self::build(req, shell, policy, None)
    }

    fn build(
        req: &Request<'_>,
        shell: &Native,
        policy: &files::Policy,
        selection: Option<original::Selection>,
    ) -> AppResult<Self> {
        let mut this = Catalog::default();
        this.projection.selection = selection;
        this.projection.provider = Some(Provider::new(&shell.context));
        let root = Branch {
            chain: vec![],
            path: Path::root(req.items),
        };
        let mut rows = this.project(req, shell, policy, &root)?;

        let mut manage = Vec::new();
        if let Some(layout) = &shell.layout {
            let mut options = Vec::new();
            for entry in &policy.view.entries {
                if entry.split {
                    separator(&mut options);
                }
                let mut row = this.app(entry.title, "", entry.action);
                row.enabled = entry.enabled_for(layout);
                row.checked = entry.checked;
                options.push(row);
            }
            if !options.is_empty() {
                manage.push(group(layout::ARRANGE_TITLE, "\u{e80a}", options));
            }
            let mut refresh = this.app(shortcuts::REFRESH.title, "\u{e72c}", Action::Refresh);
            refresh.enabled = layout.refresh;
            manage.push(refresh);
            for item in manager::history(Some(&policy.view), false)
                .into_iter()
                .flatten()
            {
                manage.push(this.row(item.title, glyph(item.choice.tag()), item.choice));
            }
            manage.push(this.new_items());
        }
        if let Some(show) = desktop_submenu::preference(req, policy.live) {
            if this.projection.selection.is_some() {
                for item in manager::history(Some(&policy.view), false)
                    .into_iter()
                    .flatten()
                {
                    manage.push(this.row(item.title, glyph(item.choice.tag()), item.choice));
                }
            }
            // Layout and native navigation remain available independently
            // of the one app branch, for both renderers.
            separator(&mut rows);
            rows.extend(manage);
            rows.push(this.row("完整原生菜单(&Y)", "\u{e8a9}", Choice::System));
            if show {
                let mut children = Vec::new();
                for &(title, choice) in desktop_submenu::COMMANDS {
                    if choice == Choice::ExitDesktop {
                        separator(&mut children);
                    }
                    children.push(this.row(title, glyph(choice.tag()), choice));
                }
                separator(&mut rows);
                rows.push(Row {
                    forward_accelerators: true,
                    ..group(desktop_submenu::TITLE, "\u{e770}", children)
                });
            }
            this.rows = rows;
            return Ok(this);
        }
        if manager::offers_icon(req) {
            manage.push(this.app("更改图标(&I)…", "\u{eb9f}", Action::CustomizeIcon));
        }
        let shelf = manager::shelf_items(req, policy.live);
        if !shelf.is_empty() {
            let items = shelf
                .iter()
                .map(|row| this.app(row.title, row.icon, Action::Shelf(row.action)))
                .collect();
            manage.push(group(manager::SHELF_TITLE, "\u{e8fd}", items));
        }
        separator(&mut rows);
        if this.projection.selection.is_some() {
            rows.extend(manage);
            rows.push(this.row("完整原生菜单(&Y)", "\u{e8a9}", Choice::System));
        } else {
            rows.push(this.management(manage, true));
        }
        this.rows = rows;
        Ok(this)
    }

    pub(in crate::menu) fn load(
        &mut self,
        index: usize,
        req: &Request<'_>,
        shell: &Native,
        policy: &files::Policy,
    ) -> AppResult<Vec<Row>> {
        if let Some(rows) = self.projection.loaded.get(&index) {
            return Ok(rows.clone());
        }
        if self.projection.stale_pages.contains(&index) {
            return Err("子菜单已关闭".into());
        }
        let page = self
            .projection
            .pages
            .get(index)
            .cloned()
            .ok_or("子菜单索引无效")?;
        self.projection.frames.push(Frame {
            index,
            opened: self.projection.opened.len(),
            commands: self.choices.len(),
            pages: self.projection.pages.len(),
        });
        let result = self.load_page(page, req, shell, policy);
        match result {
            Ok(rows) => {
                self.projection.loaded.insert(index, rows.clone());
                Ok(rows)
            }
            Err(error) => {
                // Roll back all provider frames opened for this page, including
                // invisible ancestors of collected leaves, before another load.
                self.close(index)?;
                Err(error)
            }
        }
    }

    fn load_page(
        &mut self,
        page: Page,
        req: &Request<'_>,
        shell: &Native,
        policy: &files::Policy,
    ) -> AppResult<Vec<Row>> {
        let rows = match page {
            Page::Native(branch) => self.project(req, shell, policy, &branch)?,
            Page::Folder {
                mut fixed,
                insertions,
            } => {
                // Load only ancestors of the requested leaves. The provider
                // and this folder share one projection regardless of which
                // opens first, including a single INIT / UNINIT per HMENU.
                for (at, key) in insertions.into_iter().rev() {
                    for parent in self.projection.picks[&key].parents.clone() {
                        let Some(&page) = self.projection.branches.get(&parent) else {
                            break;
                        };
                        if !self.projection.loaded.contains_key(&page) {
                            self.load(page, req, shell, policy)?;
                        }
                    }
                    if let Some(row) = &self.projection.picks[&key].row {
                        fixed.insert(at, row.clone());
                    }
                }
                organization::clean(&mut fixed);
                fixed
            }
        };
        Ok(rows)
    }

    fn project(
        &mut self,
        req: &Request<'_>,
        shell: &Native,
        policy: &files::Policy,
        branch: &Branch,
    ) -> AppResult<Vec<Row>> {
        let root = branch.chain.is_empty();
        let (menu, pos) = branch
            .chain
            .last()
            .map_or((shell.popup.0, 0), |link| (link.item.child, link.pos));
        if branch.chain.len() >= MAX_NATIVE_DEPTH || self.projection.opened.contains(&menu) {
            return Err("子菜单嵌套异常".into());
        }
        let session = self.projection.selection.is_some();
        let verify = || {
            if session {
                branch.live_position(shell)
            } else {
                branch.verify(shell).map(|_| pos)
            }
        };
        let pos = verify()?;
        if let Some(provider) = &self.projection.provider {
            let dispatch =
                || provider.message(WM_INITMENUPOPUP, WPARAM(menu.0 as _), LPARAM(pos as _));
            if let Some(selection) = &self.projection.selection {
                selection.initialize(menu, dispatch);
            } else {
                dispatch();
            }
        }
        self.projection.opened.push(menu);
        verify()?;
        layout::validate_tree(shell.popup.0)?;
        let items = level(menu, &shell.context, shell.count)?;
        self.projection.consumed += items.len();
        if self.projection.consumed > 8192 {
            return Err("系统菜单总项数过多".into());
        }
        let scope = visibility::scope(req.items);
        let mut descriptions = visibility::identify(scope, &branch.path, &items);
        let mut provided = Vec::new();
        let mut rows = organization::Rows::default();
        let mut ids = HashSet::new();
        let duplicate_ids = items
            .iter()
            .filter_map(|entry| entry.offset.filter(|id| !ids.insert(*id)))
            .collect::<HashSet<_>>();
        // The first pass registers the entire level, including hidden rows.
        // Global Shell history is never an application history command.
        for (item, description) in items.iter().zip(&mut descriptions) {
            if session && matches!(item.raw.as_deref(), Some("empty" | "emptyrecyclebin"))
                || !session
                    && (matches!(item.verb, Some("groupby" | "view" | "arrange"))
                        || files::prohibited(item.raw.as_deref(), !req.layer))
            {
                *description = None;
            }
        }
        visibility::observe(&descriptions);
        for (pos, (item, description)) in items.iter().zip(descriptions).enumerate() {
            if item.separator {
                rows.separator();
                continue;
            }
            let child = !item.child.is_invalid();
            let file = if session {
                FileVerb::Native
            } else {
                file_menu::provider(
                    item.raw.as_deref(),
                    !req.layer,
                    root && !child && req.items.is_empty(),
                )
            };
            // A blank, truncated or owner-drawn slot still owns its verb.
            // Never replace it with an unbound, possibly enabled local row.
            // Shell history is independent of the application's own history.
            if root
                && !child
                && let FileVerb::Redirect(cmd) = file
            {
                if provided.contains(&cmd) {
                    continue;
                }
                provided.push(cmd);
            }
            let Some(description) = description else {
                continue;
            };
            // A hidden provider is not a visible row, but its unambiguous
            // path may still be needed by a leaf in a separate user folder.
            let stable = description.persistent()
                && !item.offset.is_some_and(|id| duplicate_ids.contains(&id));
            let show = !stable || !hidden(&description);
            let source =
                stable && item.enabled && matches!(description.origin, MenuOrigin::Branch(_));
            if !show && !source {
                continue;
            }
            let link = Link {
                parent: menu,
                pos: pos as u32,
                item: item.clone(),
            };
            let mut chain = branch.chain.clone();
            chain.push(link);
            let next = Branch {
                chain,
                path: branch.path.child(&description),
            };
            let name = &item.name;
            let verb = item.verb.unwrap_or("extension");
            // Only the explicit root navigation may reopen the whole menu.
            // Unsupported slots stay accessible there, not as misleading actions.
            let empty = root && shell.empty.as_ref().is_some_and(|bin| bin.matches(item));
            if item.special
                || !child && !empty && item.offset.is_none_or(|id| duplicate_ids.contains(&id))
            {
                continue;
            }
            let mut proof = false;
            let mut row = if empty {
                self.row(name, glyph("empty"), Choice::EmptyBin)
            } else if file == FileVerb::Blocked {
                // The native file policy cannot authorize an anonymous
                // background leaf either. Do not offer a dead-end detour.
                Row {
                    label: name.clone(),
                    ..Default::default()
                }
            } else if child {
                let index = self.projection.pages.len();
                if source {
                    self.projection
                        .branches
                        .insert(description.key.clone(), index);
                }
                self.projection.pages.push(Page::Native(next.clone()));
                if !show {
                    continue;
                }
                Row {
                    label: name.clone(),
                    enabled: true,
                    lazy: Some(index),
                    ..Default::default()
                }
            } else if let Some(offset) = item.offset {
                if let FileVerb::Redirect(cmd) = file {
                    if !root || unique(&items, pos).is_none() {
                        continue;
                    }
                    let Some(enabled) = policy.replacement_enabled(cmd, item.enabled) else {
                        continue;
                    };
                    let mut row = self.app(policy.title(cmd), glyph(verb), Action::File(cmd));
                    row.enabled = enabled;
                    row.bitmap = item.bitmap;
                    row.checked = item.checked;
                    row.radio = item.radio;
                    row.default_item = item.default_item;
                    self.projection.proofs.insert(row.command.unwrap(), next);
                    rows.push(description.key, row);
                    continue;
                } else if !session
                    && (verb == "open" && (!root || !shell.default_open(offset))
                        || item.raw.is_none() && scope == MenuScope::RecycleBin
                        || item.verb.is_some() && unique(&items, pos).is_none())
                {
                    continue;
                } else {
                    // Also accept extensions that support numeric invocation
                    // but no canonical verb. Only the exact, verified slot
                    // from the same IContextMenu instance can authorize it.
                    proof = true;
                    let mut caption = name.clone();
                    let accelerator = shortcut(verb);
                    if !accelerator.is_empty() && !caption.contains('\t') {
                        caption.push('\t');
                        caption.push_str(accelerator);
                    }
                    self.row(&caption, glyph(verb), Choice::Native { offset, verb })
                }
            } else {
                continue;
            };
            if proof {
                self.projection.proofs.insert(row.command.unwrap(), next);
            }
            row.checked = item.checked;
            row.radio = item.radio;
            row.default_item = item.default_item;
            row.enabled &= item.enabled;
            row.bitmap = item.bitmap;
            if !stable {
                rows.push(String::new(), row);
                continue;
            }
            if !root {
                self.projection
                    .icons
                    .style(req.owner, scope, &description.key, &mut row, None);
            }
            if proof && self.projection.take_child(&description, &row) {
                continue;
            }
            rows.push(description.key, row);
        }
        if root && !session {
            if !items.iter().any(|e| e.verb == Some("openas"))
                && open_with(req)
                && let Some(key) = observe_standard(scope, "openas", "打开方式")
            {
                let row = self.row("打开方式(&H)…", glyph("openas"), Choice::OpenWith);
                rows.open_with(key, row, &self.choices);
            }
            rows.separator();
            let show_disabled = !matches!(scope, MenuScope::Other | MenuScope::RecycleBin);
            for (_, cmd, enabled) in file_menu::additions(&policy.choices, show_disabled, |cmd| {
                provided.contains(&cmd)
            }) {
                let verb = cmd.tag();
                let Some(key) = observe_standard(scope, verb, policy.title(cmd)) else {
                    continue;
                };
                let mut row = self.app(policy.title(cmd), glyph(verb), Action::File(cmd));
                row.enabled = enabled;
                rows.push(key, row);
            }
        }
        let rows = rows.finish(
            root,
            scope,
            self,
            req.owner,
            session && req.layer && policy.live,
        );
        Ok(rows)
    }

    pub(in crate::menu) fn resolve(&self, shell: &Native, id: usize) -> AppResult<Choice> {
        if self.projection.retired.contains(&id) {
            return Err("菜单命令已撤销".into());
        }
        let choice = *self.choices.get(id).ok_or("菜单会话索引无效")?;
        if matches!(choice, Choice::User(_)) && self.projection.selection.is_none() {
            return Err("预览不能启动用户菜单项".into());
        }
        if let Some(proof) = self.projection.proofs.get(&id) {
            let link = proof.chain.last().ok_or("命令缺少原始位置")?;
            let entry = &link.item;
            if !entry.child.is_invalid() || entry.special {
                return Err("不是可用的菜单命令".into());
            }
            if let Some(pick) = self.projection.picks.get(&proof.path.key)
                && pick.row.as_ref().is_some_and(|row| row.command == Some(id))
            {
                proof.verify_collected(shell, pick.scope, self.projection.selection.is_some())?;
            }
            if self.projection.selection.is_none()
                && let Some(verb) = entry.verb
            {
                let rows = level(link.parent, &shell.context, shell.count)?;
                if rows.get(link.pos as usize).is_none()
                    || unique(&rows, link.pos as usize) != entry.offset.map(|o| (o, verb))
                    || verb == "open" && !shell.default_open(shell.offset(entry.id)?)
                {
                    return Err("系统菜单命令不可用或无法唯一识别".into());
                }
            }
            // Paste availability comes from our own clipboard policy, not
            // the state of the inactive preview host's menu.
            if !entry.enabled
                && matches!(
                    choice,
                    Choice::Application(Action::File(cmd)) if file_menu::overrides_disabled(cmd)
                )
            {
                link.verify(shell)?;
                if layout::plain_slot(shell.popup.0, entry.id, EMPTY_BIN)? != Some(link.pos) {
                    return Err("粘贴命令已改变".into());
                }
            } else {
                if self.projection.selection.is_some() {
                    proof.live_position(shell)?;
                } else {
                    proof.verify(shell)?;
                }
                layout::available(shell.popup.0, entry.id, link.parent)?;
            }
            if let Choice::Native { offset, .. } = choice {
                if shell.offset(entry.id)? != offset {
                    return Err("系统菜单偏移已改变".into());
                }
                if let Some(layout) = &shell.layout {
                    layout.projected(link.parent, entry.id)?;
                }
            }
        } else if matches!(choice, Choice::Native { .. }) {
            return Err("缺少系统菜单命令绑定".into());
        }
        Ok(choice)
    }
}

pub(in crate::menu) fn observe_standard(
    scope: MenuScope,
    verb: &str,
    label: &str,
) -> Option<String> {
    let entry = standard(scope, visibility::file_verb(verb), label);
    settings::observe_menu(std::slice::from_ref(&entry));
    (!hidden(&entry)).then_some(entry.key)
}
