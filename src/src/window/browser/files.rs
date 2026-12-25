//! Bind commands to the displayed generation, not a desktop selection,
//! a path from an old popup or a row index after a sort.
use super::*;
use crate::{
    command::Action,
    operations::{
        Command,
        create::{self, Kind},
    },
};
use file_policy::completion::Completion;

struct Selection {
    tab: TabId,
    files: Arc<Files>,
    items: Vec<Bound>,
    frame: Option<Frame>,
    config: Browse,
    revision: u64,
}

impl State {
    fn file_selection(&self, tab: TabId, selected: bool) -> AppResult<Selection> {
        let page = self.browser.pages.get(&tab).ok_or("标签页已关闭")?;
        let files = page.data.as_ref().ok_or("文件夹尚不可用")?;
        let items = if selected {
            page.selected
                .iter()
                .map(|&i| files.rows[i].clone())
                .collect()
        } else {
            Vec::new()
        };
        let frame = page
            .selected
            .first()
            .and_then(|i| {
                self.canvas
                    .directories
                    .get(&tab)?
                    .cells
                    .get(&(files.base + i))
            })
            .map(|c| c.frame.clone());
        Ok(Selection {
            tab,
            files: files.clone(),
            items,
            config: page.config.clone(),
            revision: self.revision,
            frame,
        })
    }

    pub(in crate::window) fn directory_drop(&self, point: Point) -> Option<ole::Hit> {
        let board = &self.desktop.board;
        let hit = board.hit(point)?;
        let panel = board.workspace().panel(hit.panel)?;
        let tab = panel.active;
        let Some(page) = self.browser.pages.get(&tab) else {
            return panel
                .active_tab()
                .browse
                .root
                .is_some()
                .then_some(ole::Hit::Reject);
        };
        page.current.as_ref()?;
        let reject = Some(ole::Hit::Reject);
        if page.config != panel.active_tab().browse || page.config.read_only || panel.collapsed {
            return reject;
        }
        let Some(files) = &page.data else {
            return reject;
        };
        let Some(view) = self.canvas.directories.get(&tab) else {
            return reject;
        };
        if view.frame.id != hit.panel
            || !view.frame.content.contains(point)
            || !board.frames().iter().any(|f| {
                f.id == hit.panel
                    && f.bounds == view.frame.bounds
                    && f.active == tab
                    && !f.collapsed
            })
        {
            return reject;
        }
        let mut dest = &files.root;
        if let Some(Part::Item(id)) = view.frame.hit(point).map(|h| h.part) {
            let Some(i) = files.index(id) else {
                return reject;
            };
            if files.rows[i].version.is_some_and(|s| s.is_directory()) {
                dest = &files.rows[i];
            }
        }
        Some(ole::Hit::Root(dest.clone()))
    }
}

impl Selection {
    fn check(&self, host: &Surface) -> AppResult<()> {
        host.check_operation(self.revision)?;
        let state = host.state.borrow();
        if !state
            .desktop
            .board
            .workspace()
            .panels
            .iter()
            .any(|p| p.active == self.tab && !p.collapsed && p.active_tab().browse == self.config)
            || !state
                .browser
                .pages
                .get(&self.tab)
                .and_then(|p| p.data.as_ref())
                .is_some_and(|data| Arc::ptr_eq(data, &self.files))
            || !self.files.root.valid()
        {
            return Err("文件夹已改变，请刷新".into());
        }
        Ok(())
    }

    fn apply(&self, host: &Surface, action: Action, dir: &Bound) -> HostResult<()> {
        self.check(host)?;
        let root = &self.files.root;
        if dir != root && !self.items.contains(dir) {
            return Err("目标已改变".into());
        }
        if self.config.read_only
            && !matches!(
                action,
                Action::Open | Action::Properties | Action::File(Command::Copy) | Action::Refresh
            )
        {
            return Err("当前标签页为只读".into());
        }
        self.items.iter().try_for_each(Bound::validate)?;
        dir.validate()?;
        let check = || self.check(host);
        match action {
            Action::Open => {
                if self.items.is_empty() {
                    return Ok(());
                }
                for item in &self.items {
                    if !self.config.external
                        && self.items.len() == 1
                        && item.version.is_some_and(|v| v.is_directory())
                    {
                        let folder = reference(item)?;
                        let mut s = host.state.borrow_mut();
                        s.browser
                            .pages
                            .get_mut(&self.tab)
                            .unwrap()
                            .visit(Some(folder), None);
                        s.sync_directories();
                    } else {
                        if !host.files.live() || crate::session::isolated() {
                            return Err("隔离窗口不能启动文件".into());
                        }
                        shell::activate(host.dialog_owner(), item, check)?;
                    }
                }
            }
            Action::Refresh => {}
            Action::Properties => menu::properties(host.dialog_owner(), &self.items, root, &check)?,
            Action::New(kind) => {
                let created = create::in_directory(kind, dir)?;
                host.files.clear_history();
                if let Some(page) = host.state.borrow_mut().browser.pages.get_mut(&self.tab) {
                    page.created = Some(created);
                }
            }
            Action::File(cmd) => {
                if self.items.is_empty()
                    && !matches!(
                        cmd,
                        Command::Paste | Command::PasteLink | Command::Undo | Command::Redo
                    )
                {
                    return Ok(());
                }
                let mut rename = None;
                if cmd == Command::Rename {
                    let [item] = self.items.as_slice() else {
                        return Err("请选择一个文件或文件夹".into());
                    };
                    let frame = self.frame.as_ref().ok_or("请先滚动到所选项目")?;
                    let name = Path::new(&item.source)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .ok_or("文件名不可用")?;
                    let folder = item.version.is_some_and(|s| s.is_directory());
                    let Some(next) =
                        host.edit(frame, Some(self.tab), name, folder, self.revision)?
                    else {
                        return Ok(());
                    };
                    if next == name
                        || (!folder
                            && rename::extension_changed(name, &next)
                            && !rename::confirm_extension(host.dialog_owner(), item, &next)?)
                    {
                        return Ok(());
                    }
                    rename = Some(next);
                }
                let items = if matches!(cmd, Command::Paste | Command::PasteLink) {
                    &[][..]
                } else {
                    &self.items
                };
                let result = host
                    .files
                    .execute(cmd, items, dir, rename.as_deref(), &check);
                host.finish_file(Completion::command(cmd), result)?;
            }
            _ => return Err("此操作不适用于文件夹视图".into()),
        }
        Ok(())
    }
}

impl Surface {
    fn update_directory(&self, tab: TabId) {
        if let Some(feed) = self
            .state
            .borrow()
            .browser
            .pages
            .get(&tab)
            .and_then(|p| p.feed.as_ref())
        {
            feed.refresh();
        }
        self.redraw();
    }

    pub(super) fn file_action(&self, tab: TabId, action: Action) {
        self.perform(Mode::direct(action), || {
            let selected = self
                .state
                .borrow()
                .file_selection(tab, action.uses_selection())?;
            let result = selected.apply(self, action, &selected.files.root);
            if !matches!(
                action,
                Action::Open | Action::Properties | Action::File(Command::Copy | Command::Cut)
            ) {
                self.update_directory(tab);
            }
            result
        });
    }

    pub(super) fn file_menu(&self, tab: TabId, at: POINT, item: bool) {
        let unavailable = {
            let s = self.state.borrow();
            s.browser
                .pages
                .get(&tab)
                .filter(|p| p.data.is_none())
                .and_then(|_| s.canvas.directories.get(&tab).map(|v| v.frame.id))
        };
        if let Some(panel) = unavailable {
            self.panel_menu(panel, at);
            return;
        }
        self.perform(Mode::Menu, || {
            let selected = self.state.borrow().file_selection(tab, item)?;
            let dir = &selected.files.root;
            let check = || selected.check(self);
            check()?;
            let result = if item && !selected.config.read_only {
                let req = menu::Request {
                    owner: self.hwnd,
                    items: &selected.items,
                    dir,
                    layer: false,
                    at,
                    keys: crate::window::input::mods(),
                    mode: self.settings.menu_mode(),
                };
                let arrangement = menu::Arrangement::read(&self.state.borrow().desktop);
                self.settings.in_menu(|| {
                    req.show(
                        menu::Host {
                            preview: &self.preview_view,
                            dialog_owner: self.dialog_owner(),
                        },
                        &self.files,
                        arrangement,
                        &check,
                        |action, dir| selected.apply(self, action, dir),
                    )
                })
            } else {
                let mut entries = Vec::new();
                if item {
                    entries.push(("打开", Some(Action::Open)));
                    entries.push(("复制", Some(Action::File(Command::Copy))));
                } else {
                    if !selected.config.read_only {
                        entries.push(("新建文件夹", Some(Action::New(Kind::Folder))));
                        entries.push(("新建文本文档", Some(Action::New(Kind::Text("txt")))));
                        entries.push(("粘贴", Some(Action::File(Command::Paste))));
                    }
                    entries.push(("刷新", Some(Action::Refresh)));
                    entries.push(("收纳盒菜单…", None));
                }
                entries.push(("属性", Some(Action::Properties)));
                let rows: Vec<_> = entries
                    .iter()
                    .enumerate()
                    .map(|(i, (label, action))| {
                        let mut row = menu::presenter::Row::default();
                        row.label = label.to_string();
                        row.command = Some(i);
                        row.enabled = match action {
                            Some(Action::File(cmd)) => {
                                self.files.available(*cmd, &selected.items, dir)
                            }
                            _ => true,
                        };
                        row
                    })
                    .collect();
                if let Some(i) =
                    menu::containers::choose_rows(self.hwnd, at, self.theme(), &rows, &check)?
                {
                    if let Some(action) = entries[i].1 {
                        selected.apply(self, action, dir)?;
                    } else {
                        let panel = self.state.borrow().canvas.directories[&tab].frame.id;
                        self.choose_shelf(
                            self.shelf_context(),
                            menu::containers::Scope::Panel(panel),
                            &[],
                            at,
                        )?;
                    }
                }
                Ok(())
            };
            self.preview_view.close();
            self.update_directory(tab);
            result
        });
    }

    pub(super) fn file_drag(&self, tab: TabId) {
        if !self.files.live() || !self.state.borrow().source().layer || crate::session::isolated() {
            return;
        }
        self.perform(Mode::Drag, || {
            self.state.borrow_mut().browser.press = None;
            self.release();
            let selected = self.state.borrow().file_selection(tab, true)?;
            selected.check(self)?;
            if selected.config.read_only || selected.items.is_empty() {
                return Ok(());
            }
            selected.items.iter().try_for_each(Bound::validate)?;
            let names: Vec<_> = selected.items.iter().map(|b| b.source.clone()).collect();
            self.state.borrow_mut().browser.outgoing = Some(selected.items);
            let result = self.controller.start(&names, false);
            self.state.borrow_mut().browser.outgoing = None;
            self.update_directory(tab);
            self.finish_drop()?;
            result.map_err(Into::into)
        });
    }
}
