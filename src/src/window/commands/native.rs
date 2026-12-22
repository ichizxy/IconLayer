//! Windows bindings for a single command. Providers retain the last-moment
//! identity and revision checks inside their own reentrant native calls.
use super::*;
use crate::command::FileTarget;
use icon_kernel::command::{
    CreateKind,
    dispatch::{Access, Failure, Services, View},
};
use std::ops::ControlFlow;

type Popup = (containers::Context, POINT);

struct Native<'a, F> {
    surface: &'a Surface,
    create_at: Option<Point>,
    open: F,
}

impl Surface {
    pub(super) fn shell_shortcut(&self, request: Request<'_>) -> HostResult<()> {
        let paste = request.action == Action::File(Command::Paste);
        // Only local identity, focus and model checks after the final
        // GetCommandString calls. Do not re-enter the Shell at this point.
        let check_target = || {
            request.dir.validate()?;
            request.items.iter().try_for_each(Bound::validate)?;
            if unsafe { GetFocus() } != self.hwnd
                || !unsafe { IsWindowEnabled(self.hwnd) }.as_bool()
            {
                return Err("桌面已失去焦点".into());
            }
            let s = self.state.borrow();
            if self.activity.closed()
                || s.revision != request.revision
                || s.root() != *request.dir
                || (!paste && s.targets() != request.items)
            {
                return Err("桌面或选择已改变".into());
            }
            Ok(())
        };
        let validate = || {
            self.check_operation(request.revision)?;
            check_target()
        };
        let result = menu::clipboard_verb(
            self.hwnd,
            self.dialog_owner(),
            &self.files,
            &request,
            &validate,
            &check_target,
        );
        self.refresh_cut();
        if paste {
            // A provider can return before the files arrive, even on error.
            // Schedule an observation, not an invented local file receipt.
            self.publish(Event::ShellChanged)?;
        }
        result
    }

    pub(in crate::window) fn dispatch(
        &self,
        request: Request<'_>,
        shelf: Option<Popup>,
    ) -> HostResult<()> {
        self.dispatch_with_opener(request, shelf, |item, revision| {
            shell::activate(self.dialog_owner(), item, || {
                self.check_operation(revision)?;
                // Binding the default command can pump WM_ENABLE.
                if !unsafe { IsWindowEnabled(self.hwnd) }.as_bool() {
                    return Err("窗口不可用".into());
                }
                Ok(())
            })
        })
    }

    pub(in crate::window) fn dispatch_with_opener(
        &self,
        request: Request<'_>,
        shelf: Option<Popup>,
        open: impl FnMut(&Bound, u64) -> HostResult<shell::Invocation>,
    ) -> HostResult<()> {
        if crate::session::isolated() {
            menu::probe::integration::commit(request.action, self.state.borrow().items().len());
        }
        // Capture only this popup's workspace point. A keyboard shortcut
        // or a later Shell notification has no placement authority.
        let create_at = match shelf {
            Some((ctx, at))
                if matches!(request.action, Action::New(_))
                    && ctx.revision == request.revision
                    && self.state.borrow().root() == *request.dir =>
            {
                Some(self.workspace_point(at)?)
            }
            _ => None,
        };
        let mut native = Native {
            surface: self,
            create_at,
            open,
        };
        request
            .dispatch(&mut native, shelf)
            .map_err(|reason| match reason {
                Failure::Provider(error) => error,
                Failure::MissingShelf => "收纳请求已过期".into(),
                Failure::SingleItemRequired => "请只选择一个项目".into(),
                Failure::Unavailable(cmd) if matches!(cmd.target(), FileTarget::History(_)) => {
                    self.files.history_error(cmd).into()
                }
                Failure::Unavailable(_) => "当前项目不支持此操作".into(),
            })
    }
}

impl<F: FnMut(&Bound, u64) -> HostResult<shell::Invocation>> Services<Bound> for Native<'_, F> {
    type Error = HostError;
    type Shelf = Popup;

    fn check(&mut self, revision: u64, access: Access) -> HostResult<()> {
        let host = self.surface;
        // LocalView limits authority here; trial input decides which commands reach this gate.
        if access == Access::LocalView
            && host.trial.is_some()
            && !self.closed()
            && host.state.borrow().revision == revision
        {
            return Ok(());
        }
        host.check_operation(revision).map_err(Into::into)
    }

    fn closed(&self) -> bool {
        self.surface.activity.closed()
    }

    fn validate(&mut self, item: &Bound) -> HostResult<()> {
        item.validate()
    }

    fn activate(&mut self, item: &Bound, revision: u64) -> HostResult<ControlFlow<()>> {
        Ok(match (self.open)(item, revision)? {
            shell::Invocation::Cancelled => ControlFlow::Break(()),
            shell::Invocation::Dispatched => ControlFlow::Continue(()),
        })
    }

    fn can_arrange(&mut self, action: LayoutAction) -> bool {
        self.surface.state.borrow().desktop.can_apply(action)
    }

    fn present(&mut self, view: View<'_, Bound, Popup>, revision: u64) -> HostResult<()> {
        let host = self.surface;
        match view {
            View::Arrange(action) => host.arrange(action).map_err(Into::into),
            View::Refresh => host.rescan(true),
            View::Settings => host.show_settings(revision).map_err(Into::into),
            View::CustomizeIcon(item) => host.customize_icon(std::slice::from_ref(item), revision),
            View::Properties { dir, items } => {
                menu::properties(host.dialog_owner(), items, dir, &|| {
                    host.check_operation(revision)
                })
            }
            View::Shelf(command, (ctx, at), items) => host.shelf_action(command, ctx, items, at),
            View::Rename(item) => host.edit_existing(item, revision),
            View::EditCreated(item) => host.edit_created(item, revision, self.create_at.take()),
        }
    }

    fn create(&mut self, kind: CreateKind, dir: &Bound) -> HostResult<Bound> {
        let created = crate::operations::create::in_directory(kind, dir)?;
        self.surface.files.clear_history();
        let mut state = self.surface.state.borrow_mut();
        if !state.desktop.view().visible {
            state.desktop.apply(LayoutAction::Visible)?;
        }
        state.desktop.clear_history();
        Ok(created)
    }

    fn cancel_cut(&mut self) -> HostResult<()> {
        self.surface.files.cancel_cut().map_err(Into::into)
    }

    fn refresh_cut(&mut self) {
        self.surface.refresh_cut();
    }

    fn available(&mut self, command: Command, items: &[Bound], dir: &Bound) -> bool {
        self.surface.files.available(command, items, dir)
    }

    fn execute_file(
        &mut self,
        command: Command,
        items: &[Bound],
        dir: &Bound,
        revision: u64,
    ) -> HostResult<Outcome> {
        self.surface.run_file(command, items, dir, None, revision)
    }

    fn finish_file(&mut self, command: Command, receipt: HostResult<Outcome>) -> HostResult<()> {
        self.surface
            .finish_file(Completion::command(command), receipt)
    }
}
