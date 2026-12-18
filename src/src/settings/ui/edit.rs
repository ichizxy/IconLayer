//! Keyboard, tool buttons and a drop all edit the same draft, by stable key.
//! Menu indices have no meaning outside the local TrackPopupMenu call.
use super::*;
use desktop_settings::UserAction;
use desktop_settings::tree::{Destination, Kind, Step, Target};
use item::NewItem;
use windows::core::PWSTR;

#[derive(Clone, Copy)]
enum Action {
    New(Option<usize>),
    Add(NewItem),
    Edit,
    Delete,
    Collect,
    Toggle,
    Rename,
    Dissolve,
    Move(Destination),
    Choose,
    Reset,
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
        self.view.borrow().handles.iter().position(|&h| h == handle)
    }

    pub(super) fn update_actions(&self) {
        let current = self.selected();
        let movable = current.is_some_and(|i| self.view.borrow().model.can_choose_destination(i));
        unsafe {
            let _ = EnableWindow(child(self.hwnd, MOVE), movable);
        }
    }

    fn additions(&self) -> AppResult<Popup> {
        let mut menu = Popup::new()?;
        menu.add("新建分组\tCtrl+Shift+N", Some(Action::New(None)))?;
        for option in [
            NewItem::Separator,
            NewItem::App,
            NewItem::Folder,
            NewItem::Command,
        ] {
            menu.add(option.label(), Some(Action::Add(option)))?;
        }
        Ok(menu)
    }

    fn destinations(&self, i: usize) -> AppResult<Popup> {
        let mut menu = Popup::new()?;
        for (target, dest) in self.view.borrow().model.destinations(i) {
            let action = dest.map(Action::Move);
            match target {
                Target::Origin => menu.add("移回原菜单", action)?,
                Target::Root => menu.add("菜单顶层", action)?,
                Target::Folder { label, depth } => {
                    let name = format!("{}{}", "　".repeat(depth), label.replace('&', "&&"));
                    menu.add(&name, action)?;
                }
            }
        }
        Ok(menu)
    }

    fn more(&self, i: Option<usize>, context: bool) -> AppResult<Popup> {
        let mut menu = Popup::new()?;
        let view = self.view.borrow();
        let rows = view.model.rows();
        let folder = i.filter(|&i| rows[i].kind == Kind::Folder);
        if let Some(i) = i {
            let row = &rows[i];
            menu.add(
                if row.hidden {
                    "显示\tSpace"
                } else {
                    "隐藏\tSpace"
                },
                (!row.masked).then_some(Action::Toggle),
            )?;
        }
        if let Some(i) = i {
            let row = &rows[i];
            let draft = self.draft.borrow();
            let user = draft.user_action(self.scope(), &row.key);
            if !row.kind.fixed() && !matches!(user, Some(UserAction::Separator)) {
                let label = if user.is_some() {
                    "编辑快捷入口…"
                } else {
                    "名称与图标…"
                };
                menu.add(label, (!row.masked).then_some(Action::Edit))?;
            }
            if user.is_some() {
                menu.add("删除\tDel", (!row.masked).then_some(Action::Delete))?;
            }
        }
        if context {
            let enabled = unsafe { IsWindowEnabled(child(self.hwnd, MOVE)) }.as_bool();
            menu.add("移动到…\tCtrl+→", enabled.then_some(Action::Choose))?;
        }
        if i.is_some() {
            menu.add("", None)?;
        }
        for (step, label) in [
            (Step::Up, "上移\tCtrl+↑"),
            (Step::Down, "下移\tCtrl+↓"),
            (Step::Out, "移出分组\tCtrl+←"),
        ] {
            menu.add(
                label,
                i.and_then(|i| view.model.step(i, step)).map(Action::Move),
            )?;
        }
        if let Some(i) = folder {
            menu.add("", None)?;
            menu.add("新建子分组", Some(Action::New(Some(i))))?;
            menu.add("重命名\tF2", Some(Action::Rename))?;
            menu.add("解散分组，保留内容", Some(Action::Dissolve))?;
        }
        if !context {
            menu.add("", None)?;
            let active = self.draft.borrow().has_menu_rules(self.scope());
            menu.add("恢复当前范围默认设置…", active.then_some(Action::Reset))?;
        }
        Ok(menu)
    }

    pub(super) fn toolbar(&self, id: i32) -> AppResult<()> {
        let current = self.selected();
        let action = match id {
            GROUP => Some(Action::Collect),
            _ => {
                let menu = match (id, current) {
                    (ADD_ITEM, _) => self.additions()?,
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
        let step = |s| {
            current
                .and_then(|i| self.view.borrow().model.step(i, s))
                .map(Action::Move)
        };
        let action = match key {
            VK_F2 => current.map(|i| {
                if self.view.borrow().model.rows()[i].kind == Kind::Folder {
                    Action::Rename
                } else {
                    Action::Edit
                }
            }),
            VK_DELETE => Some(Action::Delete),
            VK_N if ctrl && shift => Some(Action::New(None)),
            VK_RIGHT if ctrl && unsafe { IsWindowEnabled(child(self.hwnd, MOVE)) }.as_bool() => {
                Some(Action::Choose)
            }
            VK_UP if ctrl => step(Step::Up),
            VK_DOWN if ctrl => step(Step::Down),
            VK_LEFT if ctrl => step(Step::Out),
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
        let key = |i: usize| self.view.borrow().model.rows()[i].key.clone();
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
                let name = self.view.borrow().model.new_folder_name("新建分组");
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
                    Ok(self
                        .view
                        .borrow()
                        .model
                        .first_new_folder(&nodes)
                        .unwrap_or_default()
                        .to_owned())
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
                    .view
                    .borrow()
                    .model
                    .first_child(i)
                    .unwrap_or_default()
                    .to_owned();
                self.draft
                    .borrow_mut()
                    .dissolve_folder(scope, &key(i))
                    .map(|()| first)
            }
            Action::Add(NewItem::Separator) => self.draft.borrow_mut().add_user(
                scope,
                &self.directory.roots(scope),
                None,
                "",
                UserAction::Separator,
            ),
            Action::Add(kind) => return self.item_dialog(None, Some(kind)),
            Action::Edit => {
                if let Some(i) = current {
                    return self.item_dialog(Some(i), None);
                }
                return Ok(());
            }
            Action::Delete => {
                let Some(i) = current else { return Ok(()) };
                let k = key(i);
                if self.view.borrow().model.rows()[i].masked
                    || self.draft.borrow().user_action(scope, &k).is_none()
                {
                    return Ok(());
                }
                self.draft
                    .borrow_mut()
                    .delete_user(scope, &k)
                    .map(|_| String::new())
            }
            Action::Reset => {
                let question = format!(
                    "恢复「{}」菜单？该范围的快捷入口、分组和显示设置将被移除。",
                    scope.label()
                );
                if unsafe {
                    MessageBoxW(
                        Some(self.hwnd),
                        &HSTRING::from(question),
                        w!("恢复默认设置"),
                        MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING,
                    )
                } != IDOK
                {
                    return Ok(());
                }
                self.draft.borrow_mut().reset_scope(scope);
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
        let Some(plan) = self.view.borrow().model.plan_move(i, dest) else {
            return Ok(());
        };
        let scope = self.scope();
        let parent = plan.parent.as_deref();
        let before = plan.before.as_deref();
        let result = if plan.leaf {
            let entry = self
                .directory
                .entries
                .iter()
                .find(|e| e.scope == scope && e.key == plan.source)
                .ok_or("子命令已不可用")?;
            self.draft.borrow_mut().move_child(entry, parent, before)
        } else {
            self.draft.borrow_mut().move_node(
                scope,
                &self.directory.roots(scope),
                &plan.source,
                parent,
                before,
            )
        };
        match result {
            Ok(()) => self.rebuild(Some(&plan.source)),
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
            let view = self.view.borrow();
            let row = &view.model.rows()[i];
            if row.kind != Kind::Folder {
                return Ok(());
            }
            (view.handles[i], row.label.clone())
        };
        let tree = child(self.hwnd, TREE);
        unsafe {
            let _ = SetFocus(Some(tree));
        }
        let edit = HWND(send(tree, TVM_EDITLABELW, 0, h) as _);
        if edit.is_invalid() {
            return self.message("无法编辑分组名称".into());
        }
        unsafe { SetWindowTextW(edit, &HSTRING::from(name)) }.map_err(error)?;
        send(
            edit,
            EM_SETLIMITTEXT,
            desktop_settings::organization::MAX_FOLDER_NAME_UNITS,
            0,
        );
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
        let key = self.view.borrow().model.rows()[i].key.clone();
        let scope = self.scope();
        let result = self.draft.borrow_mut().rename_folder(scope, &key, &name);
        if let Err(message) = result {
            return self.message(message);
        }
        let mut text = {
            let mut view = self.view.borrow_mut();
            view.model.renamed(i, &name);
            tree::row_text(&view.model.rows()[i])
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
