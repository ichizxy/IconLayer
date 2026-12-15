//! Commit application commands only after the popup has been dismantled.
//! A rename is a second user decision, never an implicit undo of creation.
use super::*;
use crate::{
    menu::Action,
    operations::{Command, Outcome, cut_ids},
};
use std::path::Path;

pub(super) struct PendingRename {
    item: Bound,
    parent: Bound,
    next: String,
    revision: u64,
}

impl Surface {
    pub(super) fn execute(&self, action: Action, root: &Bound, revision: u64) -> AppResult<()> {
        self.execute_request(action, root, revision, None)
    }

    pub(super) fn execute_request(
        &self,
        action: Action,
        root: &Bound,
        revision: u64,
        request: Option<(containers::Context, &[Bound], POINT)>,
    ) -> AppResult<()> {
        if crate::check::isolated() {
            crate::menu::probe::integration::commit(action, self.state.borrow().items.len());
        }
        match action {
            Action::Shelf(command) => {
                let (ctx, items, at) = request.ok_or("收纳请求已过期")?;
                self.shelf_action(command, ctx, items, at)
            }
            Action::File(cmd) => {
                let items = if matches!(
                    cmd,
                    Command::Paste | Command::PasteLink | Command::Undo | Command::Redo
                ) {
                    Vec::new()
                } else {
                    self.state.borrow().targets()
                };
                self.file_command(cmd, &items, root, revision)
            }
            Action::Refresh => self.rescan(true),
            Action::Settings => self.show_settings(revision),
            Action::CustomizeIcon => self.customize_icon(revision),
            Action::ByName => self.arrange(LayoutAction::Sort(Sort::Name)),
            Action::ByType => self.arrange(LayoutAction::Sort(Sort::Type)),
            Action::Layout(action) => self.arrange(action),
            Action::New(kind) => {
                let created = kind.create(root)?;
                self.files.clear_history();
                {
                    let mut state = self.state.borrow_mut();
                    if !state.desktop.view().visible {
                        state.desktop.apply(LayoutAction::Visible)?;
                    }
                    state.desktop.clear_history();
                }
                self.check_operation(revision)?;
                self.rescan(true)?;
                self.check_operation(revision)?;
                created.validate()?;
                let frame = {
                    let mut s = self.state.borrow_mut();
                    let (id, _) = s
                        .items
                        .iter()
                        .enumerate()
                        .find(|(id, i)| {
                            i.source == created.source
                                && s.stamps[*id]
                                    .zip(created.version)
                                    .is_some_and(|(a, b)| a.same_file(&b))
                        })
                        .ok_or("已创建；当前视图尚未显示新项目，请刷新")?;
                    s.desktop.select_created(id)?;
                    // The owned EDIT popup remains usable above a panel even
                    // when no exposed cell is free. Only the validated new
                    // object gets this anchor; hidden files stay unselected.
                    s.desktop.icon_frame(id)
                };
                self.redraw();
                self.rename_item(&created, &frame, revision)
            }
        }
    }

    pub(super) fn refresh_cut(&self) {
        let staged = self.files.cut_items();
        let mut s = self.state.borrow_mut();
        let ids = cut_ids(&staged, &s.items, &s.stamps);
        if s.canvas.cut != ids {
            s.canvas.cut = ids;
            drop(s);
            self.redraw();
        }
    }

    pub(super) fn file_command(
        &self,
        cmd: Command,
        items: &[Bound],
        dir: &Bound,
        revision: u64,
    ) -> AppResult<()> {
        self.check_operation(revision)?;
        let layout = match cmd {
            Command::Undo => Some(LayoutAction::Undo),
            Command::Redo => Some(LayoutAction::Redo),
            _ => None,
        };
        if let Some(action) = layout
            && self.state.borrow().desktop.can_apply(action)
        {
            return self.arrange(action);
        }
        if !self.files.available(cmd, items, dir) {
            self.refresh_cut();
            if matches!(cmd, Command::Undo | Command::Redo) {
                return Err(self.files.history_error(cmd).into());
            }
            return Err("当前项目不支持此操作".into());
        }
        if cmd == Command::Rename {
            let [item] = items else {
                return Err("请只选择一个项目".into());
            };
            let frame = {
                let s = self.state.borrow();
                s.desktop
                    .frames()
                    .into_iter()
                    .find(|f| !f.ghost && s.items[f.id].source == item.source)
                    .ok_or("项目已改变")?
            };
            self.rename_item(item, &frame, revision)
        } else {
            self.dispatch_file(cmd, items, dir, None, revision)
        }
    }

    fn rename_item(
        &self,
        item: &Bound,
        frame: &crate::model::Frame,
        revision: u64,
    ) -> AppResult<()> {
        // A second explicit edit supersedes any unanswered older request.
        self.pending_rename.take();
        let parent = item.parent_directory()?;
        let name = Path::new(&item.source)
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("无效文件名")?;
        let directory = item.version.is_some_and(|v| v.is_directory());
        self.check_operation(revision)?;
        let Some(next) = self.edit(frame, name, directory, revision)? else {
            return Ok(());
        };
        if next == name {
            return Ok(());
        }
        if !directory && rename::extension_changed(name, &next) {
            // A scripted isolation check supplies its exact approved leaf.
            // Never infer consent from the current selection or from F2.
            let scripted = crate::check::isolated()
                && menu::probe::rename().is_some_and(|(value, _)| value.as_ref() == Some(&next));
            if !scripted {
                self.pending_rename.replace(Some(PendingRename {
                    item: item.clone(),
                    parent,
                    next,
                    revision,
                }));
                return Ok(());
            }
        }
        self.dispatch_file(
            Command::Rename,
            std::slice::from_ref(item),
            &parent,
            Some(&next),
            revision,
        )
    }

    // Opening a modal warning inside the EDIT pump would eat the outside
    // DOWN/UP pair, or repeat the very Enter that finished editing. The
    // owner's idle timer runs after normal input, with the popup torn down.
    pub(super) fn confirm_pending_rename(&self) {
        if self.pending_rename.borrow().is_none()
            || self.state.borrow().press.is_some()
            || self.controller.active()
            || [VK_RETURN, VK_SPACE, VK_LBUTTON, VK_RBUTTON]
                .iter()
                .any(|key| unsafe { GetKeyState(key.0 as i32) } < 0)
        {
            return;
        }
        let Some(PendingRename {
            item,
            parent,
            next,
            revision,
        }) = self.pending_rename.take()
        else {
            return;
        };
        self.perform(Mode::File, || {
            self.check_operation(revision)?;
            item.validate()?;
            if !rename::confirm_extension(self.dialog_owner(), &item, &next)? {
                return Ok(());
            }
            // The prompt pumps messages. Recheck the original binding and
            // operation at dispatch; focus may now be on another item.
            self.dispatch_file(Command::Rename, &[item], &parent, Some(&next), revision)
        });
    }

    fn dispatch_file(
        &self,
        cmd: Command,
        items: &[Bound],
        dir: &Bound,
        rename: Option<&str>,
        revision: u64,
    ) -> AppResult<()> {
        self.check_operation(revision)?;
        if crate::check::isolated() {
            crate::check::operations::dispatched(cmd);
        }
        let result = self
            .files
            .execute(cmd, items, dir, rename, &|| self.check_operation(revision));
        if matches!(cmd, Command::Paste | Command::PasteLink) {
            self.finish_paste(result)
        } else {
            self.finish_file(result, !matches!(cmd, Command::Copy | Command::Cut))
        }
    }

    pub(super) fn finish_paste(&self, result: AppResult<Outcome>) -> AppResult<()> {
        self.finish_file_with(result, true, true)
    }

    // A disk operation and the following reflow have distinct outcomes. Pass
    // the receipt through before a fatal scan retires the interactive surface.
    pub(super) fn finish_file(&self, result: AppResult<Outcome>, sync: bool) -> AppResult<()> {
        self.finish_file_with(result, sync, false)
    }

    fn finish_file_with(
        &self,
        result: AppResult<Outcome>,
        sync: bool,
        paste: bool,
    ) -> AppResult<()> {
        if sync && result.as_ref().is_ok_and(Outcome::changed) {
            self.state.borrow_mut().desktop.clear_history();
        }
        self.refresh_cut();
        // Sync actual disk state even after partial or uncertain results.
        if sync && !self.closed.get() {
            self.rescan_after(true, result.as_ref().ok())?;
        }
        let outcome = result?;
        if paste && !self.closed.get() && self.files.show_paste_report(&outcome)? {
            return Ok(());
        }
        if outcome.needs_report() {
            return Err(format!("{}。", Self::file_summary(&outcome)));
        }
        Ok(())
    }

    pub(super) fn file_summary(outcome: &Outcome) -> String {
        let mut parts = Vec::new();
        if outcome.cancelled && outcome.interrupted == 0 {
            parts.push("操作已停止".to_string());
        }
        for (label, count) in [
            ("已完成", outcome.completed),
            ("已跳过", outcome.skipped),
            ("失败", outcome.failed),
            ("结果未确认", outcome.uncertain),
            ("已取消", outcome.interrupted),
            ("未尝试", outcome.unattempted),
        ] {
            if count > 0 {
                parts.push(format!("{label} {count} 项"));
            }
        }
        parts.join("，")
    }
}

#[test]
fn partial_file_summary_separates_failures_from_untouched_items() {
    let out = Outcome {
        completed: 1,
        failed: 1,
        unattempted: 1,
        ..Default::default()
    };
    assert!(out.needs_report());
    assert_eq!(
        Surface::file_summary(&out),
        "已完成 1 项，失败 1 项，未尝试 1 项"
    );
    let cancelled = Outcome {
        cancelled: true,
        unattempted: 3,
        ..Default::default()
    };
    assert!(!cancelled.needs_report());
}
