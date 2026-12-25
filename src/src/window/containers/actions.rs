//! A menu command owns its initiating request, not a later focus/selection.
//! Calls into Shell, the presenter and the settings dialog can all re-enter.
use super::*;
use crate::command::ShelfAction;
use std::collections::HashMap;

impl State {
    pub(in crate::window) fn apply_shelf_command(
        &mut self,
        command: Command,
        ids: &[usize],
        p: Point,
    ) -> AppResult<()> {
        let session = session(&mut self.shelf)?;
        session.journal.apply(
            &mut self.desktop,
            &self.layout.monitors,
            command,
            ids,
            p,
            |ws| session.store.save(ws),
        )
    }
}

impl Surface {
    pub(in crate::window) fn shelf_context(&self) -> Context {
        let s = self.state.borrow();
        Context {
            revision: s.revision,
            generation: s.generation(),
            board: s.desktop.board.revision(),
            mode: self.settings.mode(),
        }
    }

    pub(in crate::window) fn check_shelf(&self, ctx: Context) -> AppResult<()> {
        self.check_operation(ctx.revision)?;
        let s = self.state.borrow();
        if let Some(Err(e)) = &s.shelf {
            return Err(e.clone());
        }
        if self.controls != Controls::Interactive
            || s.shelf.is_none()
            || !s.desktop.board.enabled()
            || s.generation() != ctx.generation
            || s.desktop.board.revision() != ctx.board
            || self.settings.mode() != ctx.mode
            || s.revision != ctx.revision
            || self.activity.closed()
        {
            return Err("收纳会话已改变，请重试".into());
        }
        Ok(())
    }

    fn shelf_ids(&self, ctx: Context, items: &[Bound]) -> HostResult<Vec<usize>> {
        items.iter().try_for_each(Bound::validate)?;
        self.check_shelf(ctx)?;
        // Background clicks deliberately leave an earlier selection highlighted.
        if items.is_empty() {
            return Ok(Vec::new());
        }
        // The popup owns the ordered targets. Index only those names, then
        // require one exact, actionable binding per name in this generation.
        let stale = HostError::StaleItem("所选项目已改变，请重新选择");
        let mut requested = HashMap::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            if requested.insert(&item.source, index).is_some() {
                return Err(stale);
            }
        }
        let s = self.state.borrow();
        let mut ids = vec![None; items.len()];
        for (id, row) in s.items().iter().enumerate() {
            let Some(&index) = requested.get(&row.source) else {
                continue;
            };
            if ids[index].replace(id).is_some()
                || !s.desktop.can_target(id)
                || s.placeholder(id)
                || s.bind(id) != items[index]
            {
                return Err(stale);
            }
        }
        ids.into_iter().collect::<Option<_>>().ok_or(stale)
    }

    pub(in crate::window) fn shelf_action(
        &self,
        action: ShelfAction,
        ctx: Context,
        items: &[Bound],
        at: POINT,
    ) -> HostResult<()> {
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

    pub(in crate::window) fn choose_shelf(
        &self,
        ctx: Context,
        scope: Scope,
        items: &[Bound],
        at: POINT,
    ) -> HostResult<()> {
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
    ) -> HostResult<()> {
        let ids = self.shelf_ids(ctx, items)?;
        if let Command::Map(tab)
        | Command::Unmap(tab)
        | Command::External(tab)
        | Command::Confine(tab)
        | Command::ReadOnly(tab) = command
        {
            return self.configure_directory(ctx, command, tab);
        }
        if let Command::Organize(tab) = command {
            return self.organize(ctx, tab);
        }
        if let Command::Edit(panel) = command {
            return self.edit_shelf(ctx, panel, at).map_err(Into::into);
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
        self.state.borrow_mut().remember_profile();
        let original = self.state.borrow().desktop.clone();
        let before = original.board.workspace();
        let prefs = self.settings.current();
        let mut next_prefs = prefs.clone();
        let answer = self.with_editor(|| {
            crate::settings::containers::edit(
                self.dialog_owner(),
                at,
                before,
                panel,
                original.board.design(),
                &mut next_prefs.icons,
                &mut |candidate| {
                    let mut s = self.state.borrow_mut();
                    if self.activity.closed()
                        || s.suspended
                        || s.revision != ctx.revision
                        || s.generation() != ctx.generation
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
            )
        });
        let result = answer.and_then(|answer| {
            let Some(next) =
                answer.filter(|next| next != before || next_prefs.icons != prefs.icons)
            else {
                return Ok(false);
            };
            self.check_shelf(ctx)?;
            let mut s = self.state.borrow_mut();
            let changed = next_prefs.icons != prefs.icons;
            if changed {
                self.settings.commit(next_prefs.clone())?;
            }
            if &next != before {
                let saved = session(&mut s.shelf).and_then(|shelf| shelf.commit(before, &next));
                if let Err(e) = saved {
                    if changed {
                        self.settings.commit(prefs)?;
                    }
                    return Err(e);
                }
                s.desktop.set_workspace(next);
            }
            if changed {
                s.canvas.icons = std::sync::Arc::new(next_prefs.icons);
            }
            Ok(true)
        });
        if !matches!(result, Ok(true)) {
            let mut s = self.state.borrow_mut();
            if s.revision == ctx.revision && s.generation() == ctx.generation {
                s.desktop = original;
            } else {
                // A display change may have reflowed the Desktop in the
                // nested pump. Roll back the preview, not the new monitors.
                s.desktop.set_workspace(before.clone());
                s.restore_profile();
            }
        }
        self.redraw();
        self.sync_access();
        result.map(|_| ())
    }
}
