//! Keyboard, tool buttons and a drop all edit the same draft, by stable key.
//! Menu indices have no meaning outside the local TrackPopupMenu call.
use super::*;
use tree::{Kind, Row};
use windows::core::PWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Destination {
    pub parent: Option<usize>,
    pub before: Option<usize>,
}

#[derive(Clone, Copy)]
enum Action {
    New(Option<usize>),
    Collect,
    Toggle,
    Rename,
    Dissolve,
    Move(Destination),
    Choose,
    Reset,
}

pub(super) fn descendant(rows: &[Row], mut child: Option<usize>, ancestor: usize) -> bool {
    while let Some(i) = child {
        if i == ancestor {
            return true;
        }
        child = rows[i].parent;
    }
    false
}

pub(super) fn next(rows: &[Row], i: usize) -> Option<usize> {
    (i + 1..rows.len()).find(|&j| rows[j].parent == rows[i].parent && !rows[j].kind.native())
}

fn step(rows: &[Row], i: usize, key: VIRTUAL_KEY) -> Option<Action> {
    let row = &rows[i];
    if row.kind.native() {
        return None;
    }
    let parent = row.parent;
    let dest = match key {
        VK_UP => {
            let previous = (0..i)
                .rev()
                .find(|&j| rows[j].parent == parent && !rows[j].kind.native())?;
            Destination {
                parent,
                before: Some(previous),
            }
        }
        VK_DOWN => Destination {
            parent,
            before: next(rows, next(rows, i)?),
        },
        VK_LEFT => Destination {
            parent: rows[parent?].parent,
            before: next(rows, parent?),
        },
        _ => return None,
    };
    Some(Action::Move(dest))
}

struct Popup {
    menu: HMENU,
    actions: Vec<Option<Action>>,
}

impl Popup {
    fn new() -> AppResult<Self> {
        Ok(Self {
            menu: unsafe { CreatePopupMenu() }.map_err(error)?,
            actions: vec![],
        })
    }

    fn add(&mut self, label: &str, action: Option<Action>) -> AppResult<()> {
        let flags = if label.is_empty() {
            MF_SEPARATOR
        } else if action.is_some() {
            MF_ENABLED
        } else {
            MF_GRAYED
        };
        self.actions.push(action);
        unsafe { AppendMenuW(self.menu, flags, self.actions.len(), &HSTRING::from(label)) }
            .map_err(error)
    }

    fn choose(self, owner: HWND, at: POINT) -> Option<Action> {
        let id = unsafe {
            TrackPopupMenuEx(
                self.menu,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0,
                at.x,
                at.y,
                owner,
                None,
            )
        }
        .0;
        self.actions
            .get(id.checked_sub(1)? as usize)
            .copied()
            .flatten()
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.menu);
        }
    }
}

impl Dialog {
    pub(super) fn selected(&self) -> Option<usize> {
        let current = send(
            child(self.hwnd, TREE),
            TVM_GETNEXTITEM,
            TVGN_CARET as usize,
            0,
        );
        self.index(current)
    }

    pub(super) fn index(&self, handle: isize) -> Option<usize> {
        if handle == 0 {
            return None;
        }
        self.rows.borrow().iter().position(|r| r.handle == handle)
    }

    pub(super) fn update_actions(&self) {
        let current = self.selected();
        let movable = {
            let rows = self.rows.borrow();
            current.is_some_and(|i| {
                !rows[i].kind.fixed()
                    && ((!rows[i].kind.native() && rows[i].parent.is_some())
                        || rows
                            .iter()
                            .enumerate()
                            .any(|(j, r)| r.kind == Kind::Folder && !descendant(&rows, Some(j), i)))
            })
        };
        unsafe {
            let _ = EnableWindow(child(self.hwnd, MOVE), movable);
        }
    }

    fn destinations(&self, i: usize) -> AppResult<Popup> {
        let mut menu = Popup::new()?;
        let rows = self.rows.borrow();
        let destination = |parent| {
            (rows[i].parent != parent).then_some(Action::Move(Destination {
                parent,
                before: None,
            }))
        };
        if rows[i].kind.leaf() {
            menu.add(
                "移回原菜单",
                (rows[i].kind == Kind::Collected).then_some(Action::Move(Destination {
                    parent: None,
                    before: None,
                })),
            )?;
        } else {
            menu.add("菜单顶层", destination(None))?;
        }
        for (j, row) in rows.iter().enumerate() {
            if row.kind != Kind::Folder || descendant(&rows, Some(j), i) {
                continue;
            }
            let depth = std::iter::successors(row.parent, |&p| rows[p].parent).count();
            let name = format!("{}{}", "　".repeat(depth), row.label.replace('&', "&&"));
            menu.add(&name, destination(Some(j)))?;
        }
        Ok(menu)
    }

    fn more(&self, i: Option<usize>, context: bool) -> AppResult<Popup> {
        let mut menu = Popup::new()?;
        let rows = self.rows.borrow();
        let folder = i.filter(|&i| rows[i].kind == Kind::Folder);
        if let Some(i) = i {
            let row = &rows[i];
            let hidden = self
                .draft
                .borrow()
                .hidden
                .contains(&(self.scope(), row.key.clone()));
            let enabled = !self.masked.borrow().contains(&row.handle);
            menu.add(
                if hidden {
                    "显示\tSpace"
                } else {
                    "隐藏\tSpace"
                },
                enabled.then_some(Action::Toggle),
            )?;
        }
        if context {
            let enabled = unsafe { IsWindowEnabled(child(self.hwnd, MOVE)) }.as_bool();
            menu.add("移动到…\tCtrl+→", enabled.then_some(Action::Choose))?;
        }
        if i.is_some() {
            menu.add("", None)?;
        }
        for (key, label) in [
            (VK_UP, "上移\tCtrl+↑"),
            (VK_DOWN, "下移\tCtrl+↓"),
            (VK_LEFT, "移出文件夹\tCtrl+←"),
        ] {
            menu.add(label, i.and_then(|i| step(&rows, i, key)))?;
        }
        if let Some(i) = folder {
            menu.add("", None)?;
            menu.add("新建子文件夹", Some(Action::New(Some(i))))?;
            menu.add("重命名\tF2", Some(Action::Rename))?;
            menu.add("解散文件夹，保留内容", Some(Action::Dissolve))?;
        }
        if !context {
            menu.add("", None)?;
            let active = self.draft.borrow().has_tree(self.scope());
            menu.add("恢复当前场景的默认布局", active.then_some(Action::Reset))?;
        }
        Ok(menu)
    }

    pub(super) fn toolbar(&self, id: i32) -> AppResult<()> {
        let current = self.selected();
        let action = match id {
            NEW_FOLDER => Some(Action::New(None)),
            GROUP => Some(Action::Collect),
            _ => {
                let menu = match (id, current) {
                    (MOVE, Some(i)) => self.destinations(i)?,
                    (MOVE, None) => return Ok(()),
                    _ => self.more(current, false)?,
                };
                let mut r = RECT::default();
                unsafe { GetWindowRect(child(self.hwnd, id), &mut r) }.map_err(error)?;
                menu.choose(
                    self.hwnd,
                    POINT {
                        x: r.left,
                        y: r.bottom,
                    },
                )
            }
        };
        self.apply(current, action)
    }

    pub(super) fn context(&self, at: POINT) -> AppResult<()> {
        let current = self.selected();
        let action = self.more(current, true)?.choose(self.hwnd, at);
        self.apply(current, action)
    }

    pub(super) fn tree_key(&self, hwnd: HWND, key: VIRTUAL_KEY) -> bool {
        let tree = child(self.hwnd, TREE);
        if self.drag.get().is_some() {
            if key == VK_ESCAPE {
                self.cancel_drag();
            }
            return true;
        }
        let edit = send(tree, TVM_GETEDITCONTROL, 0, 0);
        if edit != 0 {
            if matches!(key, VK_ESCAPE | VK_RETURN) {
                send(tree, TVM_ENDEDITLABELNOW, (key == VK_ESCAPE) as usize, 0);
                return true;
            }
            return false;
        }
        if hwnd != tree {
            return false;
        }
        let current = self.selected();
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let action = match key {
            VK_F2 => Some(Action::Rename),
            VK_N if ctrl && shift => Some(Action::New(None)),
            VK_RIGHT if ctrl && unsafe { IsWindowEnabled(child(self.hwnd, MOVE)) }.as_bool() => {
                Some(Action::Choose)
            }
            VK_UP | VK_DOWN | VK_LEFT if ctrl => {
                current.and_then(|i| step(&self.rows.borrow(), i, key))
            }
            _ => return false,
        };
        if let Err(e) = self.apply(current, action) {
            self.failed(e);
        }
        true
    }

    fn apply(&self, current: Option<usize>, action: Option<Action>) -> AppResult<()> {
        let Some(action) = action else { return Ok(()) };
        if self.answer.get().is_some() {
            return Ok(());
        }
        let scope = self.scope();
        let key = |i: usize| self.rows.borrow()[i].key.clone();
        let result = match action {
            Action::Choose => return self.toolbar(MOVE),
            Action::Toggle => {
                let tree = child(self.hwnd, TREE);
                unsafe {
                    let _ = SetFocus(Some(tree));
                }
                send(tree, WM_KEYDOWN, VK_SPACE.0 as usize, 0);
                send(tree, WM_KEYUP, VK_SPACE.0 as usize, 0);
                return Ok(());
            }
            Action::Move(dest) => {
                if let Some(i) = current {
                    self.move_row(i, dest)?;
                }
                return Ok(());
            }
            Action::New(parent) => {
                let parent = parent.map(key);
                let roots = self.directory.roots(scope);
                let name = (1..)
                    .map(|n| {
                        if n == 1 {
                            "新建文件夹".into()
                        } else {
                            format!("新建文件夹 ({n})")
                        }
                    })
                    .find(|name| {
                        !self
                            .rows
                            .borrow()
                            .iter()
                            .any(|r| r.kind == Kind::Folder && r.label == *name)
                    })
                    .unwrap();
                self.draft
                    .borrow_mut()
                    .create_folder(scope, &roots, parent.as_deref(), &name)
            }
            Action::Collect => {
                let entries = &self.directory.entries;
                let result = self.draft.borrow_mut().auto_group(scope, entries);
                result.and_then(|count| {
                    if count == 0 {
                        return Err("没有可合并的同类菜单项".into());
                    }
                    let nodes = self
                        .draft
                        .borrow()
                        .tree(scope, &self.directory.roots(scope));
                    let rows = self.rows.borrow();
                    Ok(nodes
                        .into_iter()
                        .find(|n| {
                            matches!(n, MenuNode::Folder { .. })
                                && !rows.iter().any(|r| r.key == n.key())
                        })
                        .map(|n| n.key().to_owned())
                        .unwrap_or_default())
                })
            }
            Action::Rename => {
                if let Some(i) = current {
                    self.rename(i)?;
                }
                return Ok(());
            }
            Action::Dissolve => {
                let Some(i) = current else { return Ok(()) };
                let first = self
                    .rows
                    .borrow()
                    .iter()
                    .find(|r| r.parent == current)
                    .map(|r| r.key.clone())
                    .unwrap_or_default();
                self.draft
                    .borrow_mut()
                    .dissolve_folder(scope, &key(i))
                    .map(|()| first)
            }
            Action::Reset => {
                self.draft.borrow_mut().reset_tree(scope);
                Ok(String::new())
            }
        };
        match result {
            Ok(target) => {
                self.rebuild(Some(&target))?;
                if matches!(action, Action::New(_))
                    && let Some(i) = self.selected()
                {
                    self.rename(i)?;
                }
                Ok(())
            }
            Err(message) => self.message(message),
        }
    }

    pub(super) fn move_row(&self, i: usize, dest: Destination) -> AppResult<()> {
        let (source, kind, parent, before) = {
            let rows = self.rows.borrow();
            if rows[i].kind.fixed()
                || dest.before == Some(i)
                || descendant(&rows, dest.parent, i)
                || (rows[i].parent == dest.parent && dest.before == next(&rows, i))
            {
                return Ok(());
            }
            let key = |j: usize| rows[j].key.clone();
            (
                key(i),
                rows[i].kind,
                dest.parent.map(key),
                dest.before.map(key),
            )
        };
        let scope = self.scope();
        let result = if kind.leaf() {
            let entry = self
                .directory
                .entries
                .iter()
                .find(|e| e.scope == scope && e.key == source)
                .ok_or("子命令已不可用")?;
            self.draft
                .borrow_mut()
                .move_child(entry, parent.as_deref(), before.as_deref())
        } else {
            self.draft.borrow_mut().move_node(
                scope,
                &self.directory.roots(scope),
                &source,
                parent.as_deref(),
                before.as_deref(),
            )
        };
        match result {
            Ok(()) => self.rebuild(Some(&source)),
            Err(message) => self.message(message),
        }
    }

    pub(super) fn message(&self, text: String) -> AppResult<()> {
        self.feedback.replace(Some(text));
        self.layout_tree()?;
        invalidate(self.hwnd);
        Ok(())
    }

    fn rename(&self, i: usize) -> AppResult<()> {
        let (h, name) = {
            let rows = self.rows.borrow();
            if rows[i].kind != Kind::Folder {
                return Ok(());
            }
            (rows[i].handle, rows[i].label.clone())
        };
        let tree = child(self.hwnd, TREE);
        unsafe {
            let _ = SetFocus(Some(tree));
        }
        let edit = HWND(send(tree, TVM_EDITLABELW, 0, h) as _);
        if edit.is_invalid() {
            return self.message("无法编辑文件夹名称".into());
        }
        unsafe { SetWindowTextW(edit, &HSTRING::from(name)) }.map_err(error)?;
        send(edit, EM_SETLIMITTEXT, 48, 0);
        send(edit, EM_SETSEL, 0, -1);
        Ok(())
    }

    pub(super) fn end_rename(&self, item: &TVITEMW) -> AppResult<()> {
        if self.rebuilding.get() || item.pszText.is_null() {
            return Ok(());
        }
        let Some(i) = self.index(item.hItem.0) else {
            return Ok(());
        };
        let name = unsafe { item.pszText.to_string() }.unwrap_or_default();
        let key = self.rows.borrow()[i].key.clone();
        let scope = self.scope();
        let result = self.draft.borrow_mut().rename_folder(scope, &key, &name);
        if let Err(message) = result {
            return self.message(message);
        }
        let mut text = {
            let mut rows = self.rows.borrow_mut();
            rows[i].label = name.trim().into();
            rows[i].text()
        };
        let update = TVITEMW {
            mask: TVIF_TEXT,
            hItem: item.hItem,
            pszText: PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        send(
            child(self.hwnd, TREE),
            TVM_SETITEMW,
            0,
            (&raw const update) as isize,
        );
        if self.feedback.take().is_some() {
            self.layout_tree()?;
            invalidate(self.hwnd);
        }
        Ok(())
    }
}
