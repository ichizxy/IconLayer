use super::{browse, *};
use crate::{
    Result,
    input::{Action, ContextTarget},
    shell,
    window::{Window, appearance, organization::Menu},
};
use organizer::{Bounds, Command, ItemId};
use serde_json::json;
use windows::Win32::{Foundation::HWND, Graphics::Gdi::UpdateWindow};

fn escaped(label: &str) -> String {
    label.replace('&', "&&")
}

fn shown(edge: DockEdge) -> &'static str {
    match edge {
        DockEdge::Left => "左侧",
        DockEdge::Top => "顶部",
        DockEdge::Right => "右侧",
        DockEdge::Bottom => "底部",
    }
}

impl Window {
    pub(in crate::window) fn execute_dock(&self, hwnd: HWND, intent: Intent) -> Result<()> {
        let held = match &intent {
            Intent::Menu(id, _) | Intent::TileMenu(id, _, _) | Intent::Activate(id, _, _) => {
                Some(*id)
            }
            _ => None,
        };
        let previous = std::mem::replace(&mut self.model.borrow_mut().dock.held, held);
        self.tick_dock(hwnd);
        let result = self.dock_action(hwnd, intent);
        self.model.borrow_mut().dock.held = previous;
        self.tick_dock(hwnd);
        result
    }

    fn dock_action(&self, hwnd: HWND, intent: Intent) -> Result<()> {
        match intent {
            Intent::Commit(command) => {
                self.model.borrow_mut().commit_organizer(command)?;
            }
            Intent::DockPage(id, advance) => {
                let mut state = self.model.borrow_mut();
                let crate::window::Model { dock, geometry, .. } = &mut *state;
                dock.motion.page(id, advance, &geometry.docks);
            }
            Intent::BoxPage(id, advance) => {
                let mut state = self.model.borrow_mut();
                if let Some(view) = state.geometry.panels.iter().find(|view| view.id == id) {
                    let page = if advance {
                        view.page.saturating_add(1).min(view.last_page)
                    } else {
                        view.page.saturating_sub(1)
                    };
                    if page != view.page {
                        state.dock.box_pages.insert(id, page);
                        state.layout()?;
                    }
                }
            }
            Intent::Manage(at) => self.dock_manager(hwnd, at)?,
            Intent::Pin(items, at) => self.dock_pin_menu(hwnd, at, items)?,
            Intent::Menu(id, at) => self.dock_menu(hwnd, id, at)?,
            Intent::TileMenu(id, key, at) => self.dock_tile_menu(hwnd, id, key, at)?,
            Intent::Activate(id, TileKey::Item { item }, at) => {
                self.dock_activate(hwnd, id, &item, at)?
            }
            Intent::Activate(_, TileKey::Separator { .. }, _) => {}
        }
        Ok(())
    }

    fn dock_rows(&self) -> Vec<(BoxId, String)> {
        let model = self.model.borrow();
        model
            .organizer
            .iter()
            .flat_map(|workspace| workspace.model.containers())
            .filter(|container| container.form == ContainerForm::Dock)
            .map(|container| (container.id, escaped(&container.title)))
            .collect()
    }

    fn dock_manager(&self, hwnd: HWND, at: Point) -> Result<()> {
        let docks = self.dock_rows();
        let selected = {
            let model = self.model.borrow();
            model
                .geometry
                .selected(&model.visuals, model.input.selected())
                .into_iter()
                .map(|row| row.item)
                .collect::<Vec<_>>()
        };
        let menu = Menu::new()?;
        menu.add(1, "新建 Dock", true)?;
        if !selected.is_empty() && !docks.is_empty() {
            menu.add(2, "固定所选项目…", true)?;
        }
        for (index, (_, title)) in docks.iter().enumerate() {
            menu.add(index + 3, title, true)?;
        }
        match menu.open(hwnd, at)? as usize {
            0 => {}
            1 => {
                let mut model = self.model.borrow_mut();
                let existing = &model.organizer.as_ref().ok_or("收纳不可用")?.model;
                let title = (1..)
                    .map(|number| format!("Dock {number}"))
                    .find(|title| existing.containers().all(|view| view.title != *title))
                    .unwrap();
                let bounds = model
                    .geometry
                    .available_box_bounds(&model.profile, 0)
                    .unwrap_or_else(|_| Bounds::default());
                let edge = [
                    DockEdge::Bottom,
                    DockEdge::Left,
                    DockEdge::Top,
                    DockEdge::Right,
                ]
                .into_iter()
                .min_by_key(|edge| {
                    existing
                        .containers()
                        .filter(|view| {
                            view.form == ContainerForm::Dock && view.dock_settings.edge == *edge
                        })
                        .count()
                })
                .unwrap();
                model.commit_organizer(Command::AddDock {
                    title,
                    bounds,
                    settings: DockSettings {
                        edge,
                        auto_hide: false,
                    },
                })?;
            }
            2 => self.dock_pin_menu(hwnd, at, selected)?,
            choice => {
                if let Some((id, _)) = docks.get(choice - 3) {
                    self.execute_dock(hwnd, Intent::Menu(*id, at))?;
                }
            }
        }
        Ok(())
    }

    fn dock_pin_menu(&self, hwnd: HWND, at: Point, items: Vec<ItemId>) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let docks = self.dock_rows();
        if docks.is_empty() {
            return Ok(());
        }
        let menu = Menu::new()?;
        for (index, (_, title)) in docks.iter().enumerate() {
            menu.add(index + 1, title, true)?;
        }
        if let Some((id, _)) = (menu.open(hwnd, at)? as usize)
            .checked_sub(1)
            .and_then(|index| docks.get(index))
        {
            self.model
                .borrow_mut()
                .commit_organizer(Command::PinItems {
                    id: *id,
                    items,
                    sources: Vec::new(),
                    before: None,
                })?;
        }
        Ok(())
    }

    fn dock_menu(&self, hwnd: HWND, id: BoxId, at: Point) -> Result<()> {
        let (title, settings, has_items, owner_count) = {
            let model = self.model.borrow();
            let container = model
                .organizer
                .as_ref()
                .and_then(|workspace| workspace.model.container_view(id))
                .ok_or("Dock 已不存在")?;
            (
                container.title.clone(),
                container.dock_settings,
                container.visible_tiles().next().is_some(),
                container.members.len(),
            )
        };
        let menu = Menu::new()?;
        menu.add(1, "转为盒子", true)?;
        menu.add(2, "停靠位置…", true)?;
        menu.add(3, "自动隐藏", true)?;
        menu.check(3, settings.auto_hide);
        menu.add(4, "添加分隔线", true)?;
        if has_items {
            menu.add(5, "全部项目…", true)?;
        }
        menu.add(6, "重命名…", true)?;
        menu.add(
            7,
            if owner_count == 0 {
                "删除 Dock（保留文件）"
            } else {
                "解散 Dock（将原盒成员移回桌面）"
            },
            true,
        )?;
        let command = match menu.open(hwnd, at)? {
            1 => Command::SetContainerForm {
                id,
                form: ContainerForm::Box,
                first_box_bounds: None,
            },
            2 => {
                let menu = Menu::new()?;
                for (index, edge) in EDGES.into_iter().enumerate() {
                    menu.add(index + 1, shown(edge), true)?;
                    menu.check(index + 1, edge == settings.edge);
                }
                let Some(edge) = (menu.open(hwnd, at)? as usize)
                    .checked_sub(1)
                    .and_then(|index| EDGES.get(index).copied())
                else {
                    return Ok(());
                };
                Command::SetDockSettings {
                    id,
                    settings: DockSettings { edge, ..settings },
                }
            }
            3 => Command::SetDockSettings {
                id,
                settings: DockSettings {
                    auto_hide: !settings.auto_hide,
                    ..settings
                },
            },
            4 => Command::AddSeparator { id, before: None },
            5 => return self.dock_all_tiles(hwnd, id, at),
            6 => {
                let Some(title) = shell::prompt_box_title(hwnd, &title)? else {
                    return Ok(());
                };
                Command::RenameBox { id, title }
            }
            7 => Command::DissolveBox { id },
            _ => return Ok(()),
        };
        self.model.borrow_mut().commit_organizer(command)?;
        Ok(())
    }

    fn dock_all_tiles(&self, hwnd: HWND, id: BoxId, at: Point) -> Result<()> {
        let entries = {
            let model = self.model.borrow();
            let container = model
                .organizer
                .as_ref()
                .and_then(|workspace| workspace.model.container_view(id))
                .ok_or("Dock 已不存在")?;
            container
                .visible_tiles()
                .map(|tile| {
                    let name = if let Some(item) = tile.item() {
                        model
                            .entries
                            .iter()
                            .find(|entry| &entry.identity == item)
                            .map_or("项目不可用", |entry| entry.name.as_str())
                    } else {
                        "分隔线"
                    };
                    (tile.key(), escaped(name))
                })
                .collect::<Vec<_>>()
        };
        let mut page = 0;
        const PAGE: usize = 36;
        loop {
            let menu = Menu::new()?;
            let start = page * PAGE;
            let end = (start + PAGE).min(entries.len());
            if page > 0 {
                menu.add(1, "上一页", true)?;
            }
            for (index, (_, name)) in entries[start..end].iter().enumerate() {
                menu.add(index + 3, name, true)?;
            }
            if end < entries.len() {
                menu.add(2, "下一页", true)?;
            }
            match menu.open(hwnd, at)? as usize {
                0 => return Ok(()),
                1 => page = page.saturating_sub(1),
                2 => page += 1,
                choice => {
                    return self.dock_tile_menu(
                        hwnd,
                        id,
                        entries[start + choice - 3].0.clone(),
                        at,
                    );
                }
            }
        }
    }

    fn dock_tile_menu(&self, hwnd: HWND, id: BoxId, key: TileKey, at: Point) -> Result<()> {
        let (owner, render, folder, custom) = {
            let model = self.model.borrow();
            let organizer = &model.organizer.as_ref().ok_or("收纳不可用")?.model;
            let Some(container) = organizer.container_view(id) else {
                return Ok(());
            };
            let TileKey::Item { item } = &key else {
                let TileKey::Separator { id: separator } = key else {
                    unreachable!()
                };
                drop(model);
                let menu = Menu::new()?;
                menu.add(1, "移除分隔线", true)?;
                if menu.open(hwnd, at)? == 1 {
                    self.model
                        .borrow_mut()
                        .commit_organizer(Command::RemoveSeparator { id, separator })?;
                }
                return Ok(());
            };
            let entry = model.entries.iter().find(|entry| &entry.identity == item);
            (
                container.members.contains(item),
                entry.map(|entry| entry.id),
                entry.is_some_and(|entry| entry.folder),
                organizer.icon_override(item).is_some(),
            )
        };
        let menu = Menu::new()?;
        if render.is_some() {
            menu.add(1, if folder { "浏览目录" } else { "打开" }, true)?;
        }
        menu.add(
            2,
            if owner {
                "收回盒子"
            } else {
                "取消固定"
            },
            true,
        )?;
        menu.add(3, "在前面添加分隔线", true)?;
        menu.add(4, "移到末尾", true)?;
        if render.is_some() {
            menu.add(5, "更换图标…", true)?;
            if custom {
                menu.add(6, "恢复默认图标", true)?;
            }
            menu.add(7, "Windows 菜单…", true)?;
        }
        let TileKey::Item { ref item } = key else {
            unreachable!()
        };
        let command = match menu.open(hwnd, at)? {
            1 => return self.dock_activate(hwnd, id, item, at),
            2 => Command::UnpinItem {
                id,
                item: item.clone(),
            },
            3 => Command::AddSeparator {
                id,
                before: Some(key),
            },
            4 => Command::MoveContainerTile {
                id,
                key,
                before: None,
            },
            choice @ (5 | 6) => {
                let source = if choice == 5 {
                    let Some(source) = appearance::pick(hwnd, self.host.picker_root())? else {
                        return Ok(());
                    };
                    Some(source)
                } else {
                    None
                };
                self.model
                    .borrow_mut()
                    .set_art(&*self.host, item.clone(), source)?;
                return Ok(());
            }
            7 => {
                if let Some(render) = render {
                    self.execute_with_app_menu(
                        hwnd,
                        Action::Context {
                            target: ContextTarget::Items(vec![render]),
                            point: at,
                        },
                        false,
                    )?;
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        self.model.borrow_mut().commit_organizer(command)?;
        Ok(())
    }

    fn dock_activate(&self, hwnd: HWND, id: BoxId, item: &ItemId, at: Point) -> Result<()> {
        let row = {
            let model = self.model.borrow();
            model
                .entries
                .iter()
                .find(|entry| &entry.identity == item)
                .map(|entry| {
                    (
                        entry.id,
                        entry.folder,
                        entry.path.clone(),
                        entry.name.clone(),
                    )
                })
        };
        let Some((render, folder, path, label)) = row else {
            return Ok(());
        };
        if !folder {
            return self.execute(hwnd, Action::Open(vec![render]));
        }
        self.dock_browse(
            hwnd,
            id,
            item,
            at,
            browse::Target::directory(&*self.host, &path)?,
            label,
        )
    }

    fn dock_browse(
        &self,
        hwnd: HWND,
        id: BoxId,
        item: &ItemId,
        at: Point,
        target: browse::Target,
        label: String,
    ) -> Result<()> {
        let mut stack = vec![(target, label, 0usize)];
        loop {
            let depth = stack.len();
            let (target, label, page) = stack.last_mut().unwrap();
            let listing = target.page(*page)?;
            let menu = Menu::new()?;
            menu.add(1, "在资源管理器中打开", true)?;
            if depth > 1 {
                menu.add(2, "上一级", true)?;
            }
            if *page > 0 {
                menu.add(3, "上一页", true)?;
            }
            for (index, row) in listing.rows.iter().enumerate() {
                let name = escaped(&row.name);
                menu.add(
                    index + 5,
                    &if row.folder {
                        format!("{name} ›")
                    } else {
                        name
                    },
                    true,
                )?;
            }
            if listing.more {
                menu.add(4, "下一页", true)?;
            }
            self.model.borrow_mut().last = json!({"kind":"dock-folder-menu","dock":id,"item":item,"name":label,
                "rows":listing.rows.iter().map(|row| json!({"name":row.name,"folder":row.folder})).collect::<Vec<_>>()});
            self.report();
            unsafe {
                let _ = UpdateWindow(hwnd);
            }
            match menu.open(hwnd, at)? as usize {
                0 => return Ok(()),
                1 => return self.dock_open_child(hwnd, id, item, target, label),
                2 => {
                    stack.pop();
                }
                3 => *page = page.saturating_sub(1),
                4 => *page += 1,
                choice => {
                    let mut rows = listing.rows;
                    let picked = rows.swap_remove(choice - 5);
                    if picked.folder {
                        stack.push((picked.target, picked.name, 0));
                    } else {
                        return self.dock_open_child(hwnd, id, item, &picked.target, &picked.name);
                    }
                }
            }
        }
    }

    fn dock_open_child(
        &self,
        hwnd: HWND,
        id: BoxId,
        item: &ItemId,
        target: &browse::Target,
        label: &str,
    ) -> Result<()> {
        target.open(&*self.host, hwnd)?;
        let mut model = self.model.borrow_mut();
        model.open_dispatches += 1;
        model.last = json!({"kind":"dock-folder-open", "dock":id, "item":item,"name":label});
        Ok(())
    }
}
