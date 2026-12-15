//! A menu command owns its initiating request, not a later focus/selection.
//! Calls into Shell, the presenter and the settings dialog can all re-enter.
use super::*;
use crate::{
    menu::ShelfAction,
    shelf::{Edge, Panel, TabId},
};

fn panel(ws: &mut Workspace, id: PanelId) -> AppResult<&mut Panel> {
    ws.panel_mut(id).ok_or_else(|| "收纳盒已改变".into())
}

fn parent(ws: &Workspace, tab: TabId) -> AppResult<PanelId> {
    ws.panels
        .iter()
        .find(|p| p.tabs.iter().any(|t| t.id == tab))
        .map(|p| p.id)
        .ok_or_else(|| "标签页已改变".into())
}

impl State {
    fn apply_shelf_command(&mut self, command: Command, ids: &[usize], p: Point) -> AppResult<()> {
        use Command::*;
        let session = session(&mut self.shelf)?;
        let current = self.desktop.board.workspace();
        let items = self.desktop.layout_items();
        let mut next = current.clone();
        let mut show = None;
        match command {
            Create(shape) => {
                let monitor = self
                    .layout
                    .monitors
                    .iter()
                    .find(|m| m.work.contains(p))
                    .or_else(|| self.layout.monitors.first())
                    .ok_or("没有可用工作区")?;
                let place = placement::at(monitor, p, shape);
                let dock = shape == Shape::Dock;
                let free = dock
                    && next.panels.iter().any(|other| {
                        other.placement.screen == monitor.id
                            && other.style.layout == Shape::Dock
                            && other.style.edge == Edge::Bottom
                    });
                let id = next.create(shape, if dock { "Dock" } else { "收纳盒" }, place)?;
                let new = panel(&mut next, id)?;
                if let Some(colors) = self.desktop.board.design().initial_panel_colors() {
                    (new.style.tint, new.style.accent) = colors;
                }
                if free {
                    new.style.edge = Edge::Free;
                }
                let active = new.active;
                next.move_items(items, ids, Some(active), usize::MAX)?;
                show = Some(id);
            }
            Collect(tab) => {
                if ids.is_empty() {
                    return Err("没有可收纳的项目".into());
                }
                let id = parent(&next, tab)?;
                next.move_items(items, ids, Some(tab), usize::MAX)?;
                show = Some(id);
            }
            Release => {
                if !ids.iter().any(|&id| self.desktop.board.owner(id).is_some()) {
                    return Err("所选项目已不在收纳盒中".into());
                }
                next.move_items(items, ids, None, 0)?;
            }
            NewTab(id) => {
                let names: std::collections::HashSet<_> = panel(&mut next, id)?
                    .tabs
                    .iter()
                    .map(|t| t.name.as_str())
                    .collect();
                let name = (1..)
                    .map(|i| format!("标签页 {i}"))
                    .find(|name| !names.contains(name.as_str()))
                    .expect("finite tab list");
                next.add_tab(id, &name)?;
                show = Some(id);
            }
            Activate(tab) => {
                next.activate(tab)?;
                show = Some(parent(&next, tab)?);
            }
            Detach(tab) => {
                let id = parent(&next, tab)?;
                let source = panel(&mut next, id)?;
                if source.active != tab || source.tabs.len() < 2 {
                    return Err("标签页已改变".into());
                }
                let mut place = source.placement.clone();
                place.x += if place.x > place.width {
                    -place.width - 12
                } else {
                    40
                };
                place.y += if place.y > 48 { -40 } else { 40 };
                let new = next.detach(tab, place)?;
                let target = panel(&mut next, new)?;
                if target.style.layout == Shape::Dock && !target.style.edge.vertical() {
                    target.style.edge = Edge::Free;
                }
                show = Some(new);
            }
            RemoveTab(tab) => {
                let id = parent(&next, tab)?;
                let source = panel(&mut next, id)?;
                if source.active != tab || source.tabs.len() < 2 {
                    return Err("标签页已改变".into());
                }
                next.remove_tab(tab)?;
            }
            Convert(id, shape) => {
                next.convert(id, shape)?;
                show = Some(id);
            }
            Lock(id, locked) => panel(&mut next, id)?.locked = locked,
            Collapse(id, false) => show = Some(id),
            Collapse(id, true) => {
                panel(&mut next, id)?.collapsed = true;
                next.raise(id)?;
            }
            Dissolve(id) => next.dissolve(id)?,
            Undo | Redo => {
                next = if command == Undo {
                    session.undo.last()
                } else {
                    session.redo.last()
                }
                .ok_or("没有对应的收纳记录")?
                .restore(next);
                // History holds identities, never mutable Desktop indices.
                next.refresh(items);
            }
            Edit(_) => return Err("请通过收纳盒设置编辑".into()),
        }
        // Stage the same visibility action as file creation. A failed save
        // must not expose a hidden desktop or add an undo step to its layout.
        let mut visible = None;
        if let Some(id) = show {
            panel(&mut next, id)?.collapsed = false;
            next.raise(id)?;
            if !self.desktop.view().visible {
                let mut staged = self.desktop.clone();
                staged.apply(LayoutAction::Visible)?;
                visible = Some(staged);
            }
        }
        let changed = current != &next;
        let history = matches!(command, Undo | Redo).then_some(command);
        session.commit(current, &next, history)?;
        if let Some(staged) = visible {
            self.desktop = staged;
        }
        if changed {
            self.desktop.set_workspace(next);
        }
        if let Some(id) = show {
            // Reopening the current tab may change only the transient fold
            // and viewport, not the workspace or its history.
            self.desktop.reveal_shelf(id, ids);
        }
        Ok(())
    }
}

impl Surface {
    pub(in crate::window) fn shelf_context(&self) -> Context {
        let s = self.state.borrow();
        Context {
            revision: s.revision,
            generation: s.generation,
            board: s.desktop.board.revision(),
            mode: self.menu_mode.get(),
        }
    }

    pub(super) fn check_shelf(&self, ctx: Context) -> AppResult<()> {
        self.check_operation(ctx.revision)?;
        let s = self.state.borrow();
        if let Some(Err(e)) = &s.shelf {
            return Err(e.clone());
        }
        if self.controls != Controls::Interactive
            || s.shelf.is_none()
            || !s.desktop.board.enabled()
            || s.generation != ctx.generation
            || s.desktop.board.revision() != ctx.board
            || self.menu_mode.get() != ctx.mode
            || s.revision != ctx.revision
            || self.closed.get()
        {
            return Err("收纳会话已改变，请重试".into());
        }
        Ok(())
    }

    fn shelf_ids(&self, ctx: Context, items: &[Bound]) -> AppResult<Vec<usize>> {
        items.iter().try_for_each(Bound::validate)?;
        self.check_shelf(ctx)?;
        // Background clicks deliberately leave an earlier selection highlighted.
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let s = self.state.borrow();
        let ids = s.desktop.selection().collect::<Vec<_>>();
        if ids.len() != items.len()
            || ids.iter().zip(items).any(|(&i, item)| {
                !s.desktop.can_target(i) || s.placeholder(i) || &s.bind(i) != item
            })
        {
            return Err("所选项目已改变，请重新选择".into());
        }
        Ok(ids)
    }

    pub(in crate::window) fn shelf_action(
        &self,
        action: ShelfAction,
        ctx: Context,
        items: &[Bound],
        at: POINT,
    ) -> AppResult<()> {
        self.check_shelf(ctx)?;
        match action {
            ShelfAction::Manage => self.choose_shelf(ctx, Scope::Manage, &[], at),
            ShelfAction::Collect => {
                let ids = self.shelf_ids(ctx, items)?;
                if ids.is_empty() {
                    return Err("请选择要收纳的项目".into());
                }
                let allow_release = {
                    let s = self.state.borrow();
                    ids.iter().any(|&i| s.desktop.board.owner(i).is_some())
                };
                self.choose_shelf(ctx, Scope::Collect { allow_release }, items, at)
            }
            ShelfAction::CreateBox | ShelfAction::CreateDock => {
                let shape = if action == ShelfAction::CreateDock {
                    Shape::Dock
                } else {
                    Shape::Grid
                };
                self.run_shelf_command(ctx, Command::Create(shape), items, at)
            }
        }
    }

    pub(in crate::window) fn panel_menu(&self, panel: PanelId, at: POINT) {
        let ctx = self.shelf_context();
        self.perform(Mode::Menu, || {
            self.settings
                .in_menu(|| self.choose_shelf(ctx, Scope::Panel(panel), &[], at))
        });
    }

    fn choose_shelf(
        &self,
        ctx: Context,
        scope: Scope,
        items: &[Bound],
        at: POINT,
    ) -> AppResult<()> {
        self.check_shelf(ctx)?;
        let (workspace, history) = {
            let mut s = self.state.borrow_mut();
            (
                s.desktop.board.workspace().clone(),
                session(&mut s.shelf)?.history(),
            )
        };
        if let Some(command) =
            menu::containers::choose(self.hwnd, at, ctx.mode, &workspace, scope, history, &|| {
                self.check_shelf(ctx)
            })?
        {
            self.run_shelf_command(ctx, command, items, at)?;
        }
        Ok(())
    }

    pub(in crate::window) fn run_shelf_command(
        &self,
        ctx: Context,
        command: Command,
        items: &[Bound],
        at: POINT,
    ) -> AppResult<()> {
        let ids = self.shelf_ids(ctx, items)?;
        if let Command::Edit(panel) = command {
            return self.edit_shelf(ctx, panel, at);
        }
        let p = self.workspace_point(at)?;
        self.state
            .borrow_mut()
            .apply_shelf_command(command, &ids, p)?;
        self.redraw();
        self.sync_access();
        Ok(())
    }

    fn edit_shelf(&self, mut ctx: Context, panel: PanelId, at: POINT) -> AppResult<()> {
        let original = self.state.borrow().desktop.clone();
        let before = original.board.workspace();
        let previous = self.mode.replace(Mode::Settings);
        self.state.borrow_mut().settings_open = true;
        let answer = crate::settings::containers::edit(
            self.dialog_owner(),
            at,
            before,
            panel,
            original.board.design(),
            &mut |candidate| {
                let mut s = self.state.borrow_mut();
                if self.closed.get()
                    || s.suspended
                    || s.revision != ctx.revision
                    || s.generation != ctx.generation
                    || s.desktop.board.revision() != ctx.board
                {
                    return Err("窗口或屏幕已改变".into());
                }
                s.desktop.set_workspace(candidate.clone());
                ctx.board = s.desktop.board.revision();
                drop(s);
                self.redraw();
                Ok(())
            },
        );
        self.state.borrow_mut().settings_open = false;
        self.mode.set(previous);
        let result = answer.and_then(|answer| {
            let Some(next) = answer.filter(|next| next != before) else {
                return Ok(false);
            };
            self.check_shelf(ctx)?;
            let mut s = self.state.borrow_mut();
            session(&mut s.shelf)?.commit(before, &next, None)?;
            s.desktop.set_workspace(next);
            Ok(true)
        });
        if !matches!(result, Ok(true)) {
            let mut s = self.state.borrow_mut();
            if s.revision == ctx.revision && s.generation == ctx.generation {
                s.desktop = original;
            } else {
                // A display change may have reflowed the Desktop in the
                // nested pump. Roll back the preview, not the new monitors.
                s.desktop.set_workspace(before.clone());
            }
        }
        self.redraw();
        self.sync_access();
        result.map(|_| ())
    }
}
