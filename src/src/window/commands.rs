//! Commit application commands only after the popup has been dismantled.
//! A rename is a second user decision, never an implicit undo of creation.
use super::*;
use crate::{
    command::{Action, FileTarget, Request},
    operations::{Command, Outcome, cut_ids},
};
use file_policy::completion::{Completion, Rescan};
use std::path::Path;

pub(super) struct PendingRename {
    item: Bound,
    parent: Bound,
    next: String,
    revision: u64,
}

impl Surface {
    /// A click or automation request has already identified one exact item.
    pub(super) fn perform_item(&self, action: Action, item: Bound) {
        self.perform(Mode::direct(action), || {
            let (dir, revision) = {
                let s = self.state.borrow();
                (s.root(), s.revision)
            };
            self.dispatch(Request::bind(action, &dir, &[item], revision), None)
        });
    }

    pub(super) fn open_selection(
        &self,
        names: &[Bound],
        mut open: impl FnMut(&Bound) -> AppResult<shell::Invocation>,
    ) -> AppResult<()> {
        names.iter().try_for_each(Bound::validate)?;
        for name in names {
            // Dismissing the chooser stops the batch, just like a failed
            // launch, but leaves the surface ready without an error.
            if self.activity.closed() || open(name)? == shell::Invocation::Cancelled {
                break;
            }
        }
        Ok(())
    }

    /// Non-modal entry points bind the current selection once. A popup
    /// already has its own snapshot and calls dispatch directly.
    pub(super) fn perform_action(&self, action: Action) {
        self.perform(Mode::direct(action), || {
            let (root, revision) = {
                let s = self.state.borrow();
                (s.root(), s.revision)
            };
            self.execute(action, &root, revision)
        });
    }

    pub(super) fn execute(&self, action: Action, root: &Bound, revision: u64) -> AppResult<()> {
        let items = if action.uses_selection() {
            self.state.borrow().targets()
        } else {
            Vec::new()
        };
        self.dispatch(Request::bind(action, root, &items, revision), None)
    }

    pub(super) fn dispatch(
        &self,
        request: Request<'_>,
        shelf: Option<(containers::Context, POINT)>,
    ) -> AppResult<()> {
        let Request {
            action,
            items,
            dir: root,
            revision,
        } = request;
        if crate::check::isolated() {
            crate::menu::probe::integration::commit(action, self.state.borrow().items.len());
        }
        match action {
            Action::Shelf(command) => {
                let (ctx, at) = shelf.ok_or("收纳请求已过期")?;
                self.shelf_action(command, ctx, items, at)
            }
            Action::File(cmd) => self.file_command(cmd, items, root, revision),
            Action::Open => self.open_selection(items, |name| {
                shell::activate(self.dialog_owner(), name, || {
                    self.check_operation(revision)?;
                    // Binding the default command can pump WM_ENABLE.
                    if !unsafe { IsWindowEnabled(self.hwnd) }.as_bool() {
                        return Err("窗口不可用".into());
                    }
                    Ok(())
                })
            }),
            Action::Properties => {
                self.check_operation(revision)?;
                menu::properties(self.dialog_owner(), items, root, &|| {
                    self.check_operation(revision)
                })
            }
            Action::CancelCut => {
                let result = self.files.cancel_cut();
                self.refresh_cut();
                result
            }
            Action::Refresh => self.rescan(true),
            Action::Settings => self.show_settings(revision),
            Action::CustomizeIcon => self.customize_icon(items, revision),
            Action::ByName => self.arrange(LayoutAction::Sort(Sort::Name)),
            Action::ByType => self.arrange(LayoutAction::Sort(Sort::Type)),
            Action::Layout(action) => self.arrange(action),
            Action::New(kind) => {
                self.check_operation(revision)?;
                let created = crate::operations::create::in_directory(kind, root)?;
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

    fn file_command(
        &self,
        cmd: Command,
        items: &[Bound],
        dir: &Bound,
        revision: u64,
    ) -> AppResult<()> {
        self.check_operation(revision)?;
        if let Some(action) =
            cmd.preferred_layout(|action| self.state.borrow().desktop.can_apply(action))
        {
            return self.arrange(action);
        }
        if !self.files.available(cmd, items, dir) {
            self.refresh_cut();
            if matches!(cmd.target(), FileTarget::History(_)) {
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
        self.finish_file(Completion::command(cmd), result)
    }

    // A disk operation and the following reflow have distinct outcomes. Pass
    // the receipt through before a fatal scan retires the interactive surface.
    pub(super) fn finish_file(
        &self,
        completion: Completion,
        result: AppResult<Outcome>,
    ) -> AppResult<()> {
        let receipt = result.as_ref().ok();
        let rescan = completion.rescan(receipt);
        if rescan == Rescan::AfterChange {
            self.state.borrow_mut().desktop.clear_history();
        }
        self.refresh_cut();
        if rescan != Rescan::None && !self.activity.closed() {
            self.rescan_after(receipt)?;
        }
        if let Some(outcome) = completion.summary(result?, !self.activity.closed(), |out| {
            self.files.show_paste_report(out)
        })? {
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

#[test]
fn publication_and_external_reports_skip_relist_but_a_local_error_does_not() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        use std::fs;
        let dir = crate::fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        fs::create_dir(&primary).unwrap();
        fs::create_dir(&public).unwrap();
        let app = Window::isolated_roots(&primary, &public, vec![])?;
        let added = primary.join("new.txt");
        fs::write(&added, b"new").unwrap();
        let listed = || app.state.borrow().items.iter().any(|i| i.source == added);

        // Inject only the receipts: no system clipboard or live recycle bin.
        for cmd in [Command::Copy, Command::Cut] {
            app.finish_file(Completion::command(cmd), Ok(Outcome::done(1)))?;
            assert!(!listed());
        }
        app.state.borrow_mut().external_result = Some(Ok(Outcome::done(1)));
        app.finish_external_drop();
        assert!(app.state.borrow().external_result.is_none());
        assert!(!listed());

        let lost = app.finish_file(Completion::Local, Err("操作已失效".into()));
        assert_eq!(lost.unwrap_err(), "操作已失效");
        assert!(listed());
        Ok(())
    })
}
