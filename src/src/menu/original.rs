//! A single-use Shell popup. Desktop management and the verified Recycle
//! Bin confirmation slot use IDs outside the provider's command range.
use super::*;
use crate::operations::{Command, Operations};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

pub(super) mod owner;
mod selection;
mod view;
pub(super) use selection::{Selected, Selection};

pub(super) enum Pick {
    Shell(Selected),
    Host(Choice),
    User(desktop_settings::UserAction),
}

pub(super) enum Desktop {
    Explorer(IShellView),
    Local(shell::view::View),
}

impl Desktop {
    fn folder(&self) -> AppResult<IFolderView2> {
        match self {
            Self::Explorer(view) => view.cast().map_err(error),
            Self::Local(view) => view.folder_view(),
        }
    }
}

impl Native {
    pub(super) fn query_original(
        req: &Request<'_>,
        rename: bool,
        current: Option<crate::model::View>,
        report: &mut Report,
        validate: &dyn Fn() -> HostResult<()>,
    ) -> HostResult<Self> {
        report.stage = "query";
        report.fallback = false;
        report.source_reason = "none";
        if !req.items.is_empty() {
            report.source = "selection";
            let names: Vec<_> = req.items.iter().map(|i| i.source.clone()).collect();
            let context = shell::context(&names, None, req.owner)?;
            validate()?;
            return Self::query_with_rename(req, context, rename).map_err(Into::into);
        }
        report.source = "desktop_background";
        let explorer = shell::desktop_view().and_then(|view| {
            let context = unsafe { view.GetItemObject(SVGIO_BACKGROUND)? };
            Ok((context, view))
        });
        validate()?;
        report.source_reason = match explorer {
            Ok((context, view)) => match Self::query(req, context) {
                Ok(mut native) => {
                    native.desktop = Some(Desktop::Explorer(view));
                    return Ok(native);
                }
                Err(_) => "view_query_failed",
            },
            Err(e) if e.code() == REGDB_E_IIDNOTREG => "context_proxy_unregistered",
            Err(_) => "desktop_view_unavailable",
        };
        // Explorer's IContextMenu may not have a cross-process proxy
        // (REGDB_E_IIDNOTREG). Bind the desktop PIDL on our own STA instead.
        validate()?;
        let local = shell::view::View::desktop(req.owner).and_then(|view| {
            if let Some(current) = current
                && view::configure(&view.folder_view()?, current).is_err()
            {
                // A provider can support paste, refresh and extensions even
                // when it refuses an initial zoom or sort column.
                report.source_reason = "local_view_state_unavailable";
            }
            let menu = view.desktop_menu()?;
            Ok((menu, view))
        });
        validate()?;
        match local {
            Ok((context, view)) => match Self::query(req, context) {
                Ok(mut native) => {
                    native.desktop = Some(Desktop::Local(view));
                    report.source = "local_desktop_view";
                    return Ok(native);
                }
                Err(_) => report.source_reason = "local_view_query_failed",
            },
            Err(_) => report.source_reason = "local_view_unavailable",
        }
        // Only binding/query failure permits fallback, never a display,
        // selection, owner or invocation failure (including cancellation).
        validate()?;
        report.fallback = true;
        report.source = "folder_background";
        let context = shell::desktop_folder_menu(req.owner)?;
        validate()?;
        Self::query(req, context).map_err(Into::into)
    }

    pub(super) fn verify_desktop(&self) -> AppResult<()> {
        if let Some(Desktop::Local(view)) = &self.desktop {
            view.folder_view()?;
        }
        Ok(())
    }

    pub(super) fn track_original(
        &self,
        req: &Request<'_>,
        submenu: Option<desktop_submenu::Submenu>,
        validate: &dyn Fn() -> HostResult<()>,
        report: &mut Report,
    ) -> HostResult<Option<Pick>> {
        report.flags = self.flags;
        report.stage = "track";
        let route = Rc::new(Routing {
            local: None,
            owner: req.owner,
            provider: Provider::new(&self.context),
            group: None,
            submenu,
            original: Some(Selection::new(self, submenu)?),
            layout: None,
            filter: RefCell::default(),
            failure: RefCell::default(),
        });
        self.verify_desktop()?;
        validate()?;
        let root = self.popup.0;
        report.rows = unsafe { GetMenuItemCount(Some(root)) }.max(0) as usize;
        let id = self.popup_host(req, validate).track(
            owner::Binding::Original(Rc::as_ptr(&route) as usize),
            |hwnd| {
                route.original.as_ref().unwrap().popup_owner(hwnd);
                route.track_at(root, req.at, hwnd)
            },
        )?;
        if id == 0 {
            return Ok(None);
        }
        report.stage = "selection";
        let selected = route.original.as_ref().unwrap().resolve(self, id)?;
        validate()?;
        Ok(Some(selected))
    }
}

/// The same dialog owner, file service and view must survive selection
/// through dispatch, including an explicit switch to the system menu.
pub(super) struct CommandHost<'a> {
    pub dialog_owner: HWND,
    pub operations: &'a Operations,
    pub arrangement: &'a Arrangement,
}

impl Request<'_> {
    pub(super) fn original(
        &self,
        host: CommandHost<'_>,
        validate: &dyn Fn() -> HostResult<()>,
        execute: impl FnOnce(Action, &Bound) -> HostResult<()>,
        report: &mut Report,
    ) -> HostResult<()> {
        let focus = unsafe { GetFocus() };
        let validate = || {
            validate()?;
            if unsafe { GetFocus() } != focus {
                return Err("菜单宿主已失去焦点".into());
            }
            Ok(())
        };
        report.original = true;
        // organize records the setting snapshot; original records the actual route.
        report.provider = "system_classic";
        let rename = self.items.len() == 1
            && host
                .operations
                .available(Command::Rename, self.items, self.dir);
        let native = Native::query_original(
            self,
            rename,
            Some(host.arrangement.current),
            report,
            &validate,
        )?;
        self.run_original(native, host, &validate, execute, report)
    }

    pub(super) fn run_original(
        &self,
        mut native: Native,
        host: CommandHost<'_>,
        validate: &dyn Fn() -> HostResult<()>,
        execute: impl FnOnce(Action, &Bound) -> HostResult<()>,
        report: &mut Report,
    ) -> HostResult<()> {
        // Outside Explorer the Shell can mark "empty" disabled for a full bin.
        // Keep the original menu and replace only its verified empty slot.
        files::prepare_bin(&mut native, self, host.operations, shell::recycle::occupied)?;
        let submenu = desktop_submenu::Submenu::attach_if_enabled(
            native.popup.0,
            self,
            host.operations.live(),
        )?;
        let pick = native.track_original(self, submenu, validate, report)?;
        self.finish_session(native, pick, host, validate, execute, report)
    }

    pub(super) fn finish_session(
        &self,
        native: Native,
        pick: Option<Pick>,
        host: CommandHost<'_>,
        validate: &dyn Fn() -> HostResult<()>,
        execute: impl FnOnce(Action, &Bound) -> HostResult<()>,
        report: &mut Report,
    ) -> HostResult<()> {
        let CommandHost {
            dialog_owner,
            operations,
            arrangement,
        } = host;
        let selected = match pick {
            None => return Ok(()),
            Some(Pick::Shell(selected)) => selected,
            Some(Pick::User(action)) => {
                drop(native);
                validate()?;
                return launch::dispatch(
                    report,
                    self.layer && operations.live() && !crate::session::isolated(),
                    action,
                    |target| target.start(dialog_owner),
                )
                .map_err(Into::into);
            }
            Some(Pick::Host(Choice::EmptyBin)) => {
                report.command = Choice::EmptyBin.tag();
                report.dispatch_owner = "shell";
                report.stage = "invoke";
                return self.confirm_empty(&native, operations, dialog_owner, validate, report);
            }
            Some(Pick::Host(choice)) => {
                drop(native);
                validate()?;
                report.command = choice.tag();
                report.dispatch_owner = "host";
                report.count = 1;
                return match choice {
                    Choice::Application(Action::Shelf(command))
                        if !manager::shelf_items(self, operations.live())
                            .iter()
                            .any(|row| row.action == command) =>
                    {
                        Err("收纳命令已不可用".into())
                    }
                    Choice::Application(action) => execute(action, self.dir),
                    Choice::ExitDesktop => {
                        desktop_submenu::exit(self, operations.live()).map_err(Into::into)
                    }
                    _ => Err("无效的桌面命令".into()),
                };
            }
        };
        let command = self.popup_verb(&native, dialog_owner, selected.offset);
        let verb = selected.verb.as_deref();
        let view = if self.items.is_empty() {
            view::Change::prepare(&native, &selected)
        } else {
            None
        };
        selected.verify(&native)?;
        native.verify_desktop()?;
        validate()?;
        if native.flags & CMF_CANRENAME != 0
            && verb == Some("rename")
            && selected.path.parent == native.popup.0
        {
            // CMF_CANRENAME asks the caller to provide the visible editor.
            report.dispatch_owner = "host";
            report.command = "rename";
            report.count = 1;
            report.stage = "rename";
            drop(native);
            validate()?;
            return execute(Action::File(Command::Rename), self.dir);
        }
        report.command = "system_verb";
        report.dispatch_owner = "shell";
        report.stage = "invoke";
        let before = if operations.live() && matches!(verb, Some("copy" | "cut")) {
            unsafe { GetClipboardSequenceNumber() }
        } else {
            0
        };
        let result = report.invoke(|| command.invoke());
        operations.observe_shell(
            verb,
            self.items,
            before,
            result.is_ok() && !report.cancelled,
        );
        result?;
        if !report.cancelled
            && let Some(view) = view
        {
            report.stage = "view_sync";
            if let Some(action) = view.action(arrangement)? {
                execute(action, self.dir)?;
            }
        }
        Ok(())
    }
}
