//! A single-use Shell popup. The opt-in IconLayer branch owns a separate
//! command range; Shell commands never pass through the app file policy.
use super::*;
use crate::operations::{Command, Operations};
use std::cell::Cell;
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

mod view;

pub(super) enum Pick {
    Shell(Selected),
    Host(Choice),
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
        validate: &dyn Fn() -> AppResult<()>,
    ) -> AppResult<Self> {
        report.stage = "query";
        report.fallback = false;
        report.source_reason = "none";
        if !req.items.is_empty() {
            report.source = "selection";
            let names: Vec<_> = req.items.iter().map(|i| i.source.clone()).collect();
            let context = shell::context(&names, None, req.owner)?;
            validate()?;
            return Self::query_with_rename(req, context, rename);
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
        Self::query(req, context)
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
        validate: &dyn Fn() -> AppResult<()>,
        report: &mut Report,
    ) -> AppResult<Option<Pick>> {
        report.flags = self.flags;
        report.stage = "track";
        let route = Rc::new(Routing {
            owner: req.owner,
            provider: Provider::new(&self.context),
            group: None,
            submenu,
            original: Some(Selection::new(self)),
            layout: None,
            filter: RefCell::default(),
            failure: RefCell::default(),
        });
        self.verify_desktop()?;
        validate()?;
        let root = self.popup.0;
        report.rows = unsafe { GetMenuItemCount(Some(root)) }.max(0) as usize;
        let id = route.track(root, req.at);
        if id == 0 {
            return Ok(None);
        }
        report.stage = "selection";
        if let Some(choice) = desktop_submenu::resolve(route.submenu, root, id)? {
            return Ok(Some(Pick::Host(choice)));
        }
        let offset = self.offset(id)?;
        let selected = route.original.as_ref().unwrap().resolve(id, offset)?;
        validate()?;
        Ok(Some(Pick::Shell(selected)))
    }
}

struct Receipt {
    path: layout::Lineage,
    verb: Option<String>,
}

pub(super) struct Selection {
    root: HMENU,
    context: IContextMenu,
    count: u32,
    highlight: Cell<Option<(HMENU, u32)>>,
    closing: RefCell<Option<AppResult<Receipt>>>,
}

impl Selection {
    fn new(native: &Native) -> Self {
        Self {
            root: native.popup.0,
            context: native.context.clone(),
            count: native.count,
            highlight: Cell::default(),
            closing: RefCell::default(),
        }
    }

    pub(super) fn selected(&self, w: WPARAM, l: LPARAM) {
        if l.0 == 0 {
            return; // the final "menu closed" notification
        }
        self.closing.take();
        let flags = (w.0 >> 16) as u32;
        self.highlight.set(
            (flags & (MF_POPUP | MF_SEPARATOR | MF_DISABLED | MF_GRAYED).0 == 0)
                .then_some((HMENU(l.0 as _), w.0 as u32 & 0xffff)),
        );
    }

    // Save a live, enabled lineage *before* the handler can dismantle its
    // dynamic branch. Never invoke an offset on the strength of a label.
    pub(super) fn closing(&self, menu: HMENU) {
        let Some((parent, id)) = self.highlight.get() else {
            return;
        };
        if menu != parent || id < FIRST || id - FIRST >= self.count {
            return;
        }
        let receipt = layout::Lineage::current(self.root, id).and_then(|path| {
            if path.parent != parent {
                return Err("菜单选中路径已改变".into());
            }
            let verb = catalog::canonical(&self.context, id - FIRST);
            path.verify(self.root, false)?;
            Ok(Receipt { path, verb })
        });
        self.closing.replace(Some(receipt));
    }

    fn resolve(&self, id: u32, offset: u32) -> AppResult<Selected> {
        let verb = catalog::canonical(&self.context, offset);
        let (path, withdrawn) = match self.closing.take().transpose()? {
            Some(receipt) => {
                if receipt.path.id != id || receipt.verb != verb {
                    return Err("菜单命令绑定已改变".into());
                }
                (receipt.path, verb.is_some())
            }
            None => {
                let path = layout::Lineage::current(self.root, id)?;
                if path.parent != self.root && self.highlight.get() != Some((path.parent, id)) {
                    return Err("无法核验选中的子菜单".into());
                }
                (path, false)
            }
        };
        path.verify(self.root, withdrawn)?;
        Ok(Selected {
            path,
            offset,
            verb,
            withdrawn,
        })
    }
}

pub(super) struct Selected {
    path: layout::Lineage,
    pub(super) offset: u32,
    pub(super) verb: Option<String>,
    withdrawn: bool,
}

impl Selected {
    pub(super) fn verify(&self, native: &Native) -> AppResult<()> {
        if native.offset(self.path.id)? != self.offset
            || catalog::canonical(&native.context, self.offset) != self.verb
        {
            return Err("系统命令已改变".into());
        }
        self.path.verify(native.popup.0, self.withdrawn)
    }
}

impl Request<'_> {
    pub(super) fn original(
        &self,
        dialog_owner: HWND,
        operations: &Operations,
        arrangement: &Arrangement,
        validate: &dyn Fn() -> AppResult<()>,
        execute: impl FnOnce(Action, &Bound) -> AppResult<()>,
        report: &mut Report,
    ) -> AppResult<()> {
        let focus = unsafe { GetFocus() };
        let validate = || {
            validate()?;
            if unsafe { GetFocus() } != focus {
                return Err("菜单宿主已失去焦点".into());
            }
            Ok(())
        };
        report.original = true;
        report.organize = false;
        report.provider = "system_classic";
        let rename =
            self.items.len() == 1 && operations.available(Command::Rename, self.items, self.dir);
        let native =
            Native::query_original(self, rename, Some(arrangement.current), report, &validate)?;
        self.run_original(
            native,
            dialog_owner,
            operations,
            arrangement,
            &validate,
            execute,
            report,
        )
    }

    pub(super) fn run_original(
        &self,
        native: Native,
        dialog_owner: HWND,
        operations: &Operations,
        arrangement: &Arrangement,
        validate: &dyn Fn() -> AppResult<()>,
        execute: impl FnOnce(Action, &Bound) -> AppResult<()>,
        report: &mut Report,
    ) -> AppResult<()> {
        let submenu =
            desktop_submenu::Submenu::attach_if_enabled(native.popup.0, self, operations.live())?;
        let selected = match native.track_original(self, submenu, validate, report)? {
            None => return Ok(()),
            Some(Pick::Shell(selected)) => selected,
            Some(Pick::Host(choice)) => {
                drop(native);
                validate()?;
                report.command = choice.tag();
                report.dispatch_owner = "host";
                report.count = 1;
                return match choice {
                    Choice::Application(action) => execute(action, self.dir),
                    Choice::ExitDesktop => desktop_submenu::exit(self, operations.live()),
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
