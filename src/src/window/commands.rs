//! Commit application commands only after the popup has been dismantled.
//! A rename is a second user decision, never an implicit undo of creation.
mod native;

use super::*;
use crate::{
    command::{Action, Request},
    operations::{Command, Outcome, cut_ids},
};
use file_policy::completion::Completion;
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
            if action == Action::Open && self.enter_shelf_folder(&item)? {
                return Ok(());
            }
            self.dispatch(Request::bind(action, &dir, &[item], revision), None)
        });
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

    pub(super) fn execute(&self, action: Action, root: &Bound, revision: u64) -> HostResult<()> {
        let items = if action.uses_selection() {
            self.state.borrow().targets()
        } else {
            Vec::new()
        };
        if action == Action::Open && items.len() == 1 && self.enter_shelf_folder(&items[0])? {
            return Ok(());
        }
        let request = Request::bind(action, root, &items, revision);
        // Only fresh key commands can take this route. A popup, drag or
        // explicit app operation has already chosen its command owner.
        if let Action::File(Command::Copy | Command::Cut | Command::Paste) = action
            && self.controls == Controls::Interactive
            && self.trial.is_none()
            && self.state.borrow().source().layer
            && self.files.live()
            && !crate::session::isolated()
        {
            return self.shell_shortcut(request);
        }
        self.dispatch(request, None)
    }

    pub(super) fn refresh_cut(&self) {
        if self.sync_cut() {
            self.redraw();
        }
    }

    pub(super) fn sync_cut(&self) -> bool {
        let staged = self.files.cut_items();
        let mut s = self.state.borrow_mut();
        let ids = cut_ids(&staged, s.listing());
        if s.canvas.cut != ids {
            s.canvas.cut = ids;
            return true;
        }
        false
    }

    fn edit_created(&self, created: &Bound, revision: u64, at: Option<Point>) -> HostResult<()> {
        let frame = {
            let mut s = self.state.borrow_mut();
            let (id, _) = s
                .items()
                .iter()
                .enumerate()
                .find(|(id, i)| {
                    i.source == created.source
                        && s.listing()
                            .version(*id)
                            .zip(created.version)
                            .is_some_and(|(a, b)| a.same_file(&b))
                })
                .ok_or("已创建；当前视图尚未显示新项目，请刷新")?;
            // Position the verified row before panel avoidance and selection.
            // A drag-like placement would otherwise clear an active sort.
            if let Some(at) = at
                && !s.desktop.view().auto
                && s.desktop.view().sort.is_none()
                && s.desktop.board.owner(id).is_none()
                && s.desktop.in_work_area(at)
            {
                s.desktop.place_created(&[(id, at)]);
            }
            s.desktop.select_created(id)?;
            // Only the validated new object gets this anchor, even when
            // there is no exposed cell. Hidden files stay unselected.
            s.desktop.icon_frame(id)
        };
        self.redraw();
        self.rename_item(created, &frame, revision)
    }

    fn edit_existing(&self, item: &Bound, revision: u64) -> HostResult<()> {
        let frame = {
            let s = self.state.borrow();
            s.desktop
                .frames()
                .into_iter()
                .find(|f| !f.ghost && s.items()[f.id].source == item.source)
                .ok_or(HostError::StaleItem("项目已改变"))?
        };
        self.rename_item(item, &frame, revision)
    }

    fn rename_item(
        &self,
        item: &Bound,
        frame: &crate::model::Frame,
        revision: u64,
    ) -> HostResult<()> {
        // A second explicit edit supersedes any unanswered older request.
        self.pending_rename.take();
        let parent = item.parent_directory()?;
        let name = Path::new(&item.source)
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("无效文件名")?;
        let directory = item.version.is_some_and(|v| v.is_directory());
        self.check_operation(revision)?;
        let Some(next) = self.edit(frame, None, name, directory, revision)? else {
            return Ok(());
        };
        if next == name {
            return Ok(());
        }
        if !directory && rename::extension_changed(name, &next) {
            // A scripted isolation check supplies its exact approved leaf.
            // Never infer consent from the current selection or from F2.
            let scripted = crate::session::isolated()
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
        self.commit_rename(item, &parent, &next, revision)
    }

    // Opening a modal warning inside the EDIT pump would eat the outside
    // DOWN/UP pair, or repeat the very Enter that finished editing. The
    // owner's idle timer runs after normal input, with the popup torn down.
    pub(super) fn confirm_pending_rename(&self) {
        #[cfg(test)]
        use crate::check::menus::key_down;
        #[cfg(not(test))]
        let key_down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) } < 0;
        if self.pending_rename.borrow().is_none()
            || self.state.borrow().mouse().held()
            || self.controller.active()
            || [VK_RETURN, VK_SPACE, VK_LBUTTON, VK_RBUTTON]
                .into_iter()
                .any(key_down)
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
            self.commit_rename(&item, &parent, &next, revision)
        });
    }

    fn commit_rename(
        &self,
        item: &Bound,
        parent: &Bound,
        next: &str,
        revision: u64,
    ) -> HostResult<()> {
        self.check_operation(revision)?;
        let result = self.run_file(
            Command::Rename,
            std::slice::from_ref(item),
            parent,
            Some(next),
            revision,
        );
        self.finish_file(Completion::command(Command::Rename), result)
    }

    fn run_file(
        &self,
        cmd: Command,
        items: &[Bound],
        dir: &Bound,
        rename: Option<&str>,
        revision: u64,
    ) -> HostResult<Outcome> {
        if crate::session::isolated() {
            crate::operations::observe::dispatched(cmd);
        }
        self.files
            .execute(cmd, items, dir, rename, &|| self.check_operation(revision))
    }

    // A disk operation and the following reflow have distinct outcomes. Pass
    // the receipt through before a fatal scan retires the interactive surface.
    pub(super) fn finish_file(
        &self,
        completion: Completion,
        result: HostResult<Outcome>,
    ) -> HostResult<()> {
        let receipt = result.as_ref().ok();
        self.publish(Event::FileFinished {
            rescan: completion.rescan(receipt),
            receipt,
        })?;
        if let Some(outcome) = completion.summary(result?, !self.activity.closed(), |out| {
            self.files.show_paste_report(out)
        })? {
            return Err(format!("{}。", Self::file_summary(&outcome)).into());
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
        let listed = || app.state.borrow().items().iter().any(|i| i.source == added);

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
        assert_eq!(lost.unwrap_err().message(), "操作已失效");
        assert!(listed());
        Ok(())
    })
}
