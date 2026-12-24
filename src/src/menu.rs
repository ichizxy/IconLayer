//! Classic Shell menus. Extensions own their text, drawing and verbs.
//! The surface owns the top-level menu, layout actions and settings.
mod catalog;
pub(crate) mod containers;
mod desktop_submenu;
pub use crate::operations::create;
mod files;
mod launch;
mod layout;
mod manager;
mod mirror;
pub(crate) mod mode;
mod original;
mod shortcut;
pub(crate) use shortcut::clipboard_verb;
pub(crate) mod shortcuts;
#[cfg(test)]
pub(crate) use desktop_settings::catalog::identity::{default_entries, history_keys};
pub mod probe;
pub use crate::command::{Action, ShelfAction};
use catalog::{Catalog, Choice};
pub(crate) use layout::Arrangement;
pub use mode::{Mode, Source, parse};
pub mod presenter;
use crate::failure::{HostError, HostResult};
use crate::{
    AppResult,
    model::Mods,
    shell::{
        self, error,
        invoke::{Origin, Verb},
    },
    snapshot::Bound,
};
use std::{cell::RefCell, rc::Rc};
use windows::{
    Win32::{
        Foundation::*,
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::Interface,
};

const FIRST: u32 = 1;
const LAST: u32 = 0x7fff;

// A skin may copy an application row into another HMENU. Unlike command
// IDs, these item-data stamps are not reused when a new popup opens.
fn next_menu_stamp() -> usize {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0x4d00_0001);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            // DestroyMenu recursively frees any still-attached descendants.
            if IsMenu(self.0).as_bool() {
                let _ = DestroyMenu(self.0);
            }
        }
    }
}

struct Provider {
    v3: Option<IContextMenu3>,
    v2: Option<IContextMenu2>,
}

impl Provider {
    fn new(context: &IContextMenu) -> Self {
        Self {
            v3: context.cast().ok(),
            v2: context.cast().ok(),
        }
    }

    fn message(&self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        unsafe {
            if let Some(v3) = &self.v3 {
                let mut result = LRESULT(0);
                if (v3.vtable().HandleMenuMsg2)(v3.as_raw(), msg, w, l, &mut result) == S_OK {
                    return Some(result);
                }
            } else if msg != WM_MENUCHAR
                && let Some(v2) = &self.v2
                && (v2.vtable().HandleMenuMsg)(v2.as_raw(), msg, w, l) == S_OK
            {
                return Some(LRESULT(isize::from(matches!(
                    msg,
                    WM_DRAWITEM | WM_MEASUREITEM
                ))));
            }
        }
        None
    }
}

struct Routing {
    local: Option<catalog::LocalGuard>,
    owner: HWND,
    provider: Provider,
    group: Option<manager::Group>,
    submenu: Option<desktop_submenu::Submenu>,
    original: Option<original::Selection>,
    layout: Option<Rc<layout::Layout>>,
    filter: RefCell<Option<catalog::Filter>>,
    failure: RefCell<Option<String>>,
}
thread_local! {
    static ROUTE: RefCell<Option<Rc<Routing>>> = const { RefCell::new(None) };
}

struct RestoreRoute(Option<Rc<Routing>>);

impl Drop for RestoreRoute {
    fn drop(&mut self) {
        drop(ROUTE.replace(self.0.take()));
    }
}

impl Routing {
    fn track(self: &Rc<Self>, menu: HMENU, at: POINT) -> u32 {
        self.track_at(menu, at, self.owner)
    }

    fn track_at(self: &Rc<Self>, menu: HMENU, at: POINT, popup_owner: HWND) -> u32 {
        let _restore = RestoreRoute(ROUTE.replace(Some(self.clone())));
        unsafe {
            TrackPopupMenuEx(
                menu,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                at.x,
                at.y,
                popup_owner,
                None,
            )
        }
        .0 as u32
    }
}

pub fn forward(owner: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    if matches!(
        msg,
        WM_INITMENUPOPUP | WM_UNINITMENUPOPUP | WM_MENUSELECT | WM_MENUCHAR
    ) || (matches!(msg, WM_DRAWITEM | WM_MEASUREITEM) && w.0 == 0)
    {
        let route = ROUTE.with_borrow(Clone::clone);
        if let Some(route) = route.filter(|r| r.owner == owner)
            && let Some(local) = &route.local
        {
            return local.forward(&route, msg, w, l);
        }
    }
    if msg == WM_INITMENUPOPUP {
        mirror::init(owner, HMENU(w.0 as _));
    } else if msg == WM_UNINITMENUPOPUP {
        mirror::uninit(owner, HMENU(w.0 as _));
    }
    probe::message(owner, msg, w, l);
    if msg == WM_MENUSELECT {
        mirror::selected(owner, w, l);
        if crate::session::isolated() {
            probe::integration::selected(owner, w, l);
        }
        if let Some(route) = ROUTE.with_borrow(Clone::clone).filter(|r| r.owner == owner) {
            if let Some(layout) = &route.layout {
                layout.selected(w, l);
            }
            if let Some(selection) = &route.original {
                selection.selected(w, l);
            }
        }
    }
    if !matches!(
        msg,
        WM_INITMENUPOPUP | WM_UNINITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) || (matches!(msg, WM_DRAWITEM | WM_MEASUREITEM) && w.0 != 0)
    {
        return None;
    }
    // Release the TLS borrow before calling third-party code.
    let active = ROUTE
        .with_borrow(Clone::clone)
        .filter(|r| r.owner == owner)?;
    let ours = |h: usize| {
        active.submenu.is_some_and(|s| s.owns(h))
            || active.group.is_some_and(|g| {
                g.shelf.is_some_and(|(menu, _)| menu.0 as usize == h) || h == g.menu.0 as usize
            })
            || active
                .layout
                .as_ref()
                .is_some_and(|a| a.arrange.0 as usize == h)
    };
    if msg == WM_UNINITMENUPOPUP
        && let Some(selection) = &active.original
    {
        selection.closing(HMENU(w.0 as _));
    }
    if (matches!(msg, WM_INITMENUPOPUP | WM_UNINITMENUPOPUP) && ours(w.0))
        || (msg == WM_MENUCHAR && ours(l.0 as usize))
    {
        return None;
    }
    let dispatch = || active.provider.message(msg, w, l);
    let result = if msg == WM_INITMENUPOPUP
        && let Some(selection) = &active.original
    {
        selection.initialize(HMENU(w.0 as _), dispatch)
    } else {
        dispatch()
    };
    if msg == WM_UNINITMENUPOPUP
        && let Some(selection) = &active.original
    {
        selection.closed(HMENU(w.0 as _));
    }
    if msg == WM_INITMENUPOPUP
        && let Ok(mut slot) = active.filter.try_borrow_mut()
        && let Some(filter) = slot.as_mut()
        && let Err(e) = filter.init(HMENU(w.0 as _))
    {
        active.failure.replace(Some(e));
        let _ = unsafe { EndMenu() };
    }
    result
}

pub struct Request<'a> {
    pub owner: HWND,
    pub items: &'a [Bound],
    pub dir: &'a Bound,
    pub layer: bool,
    pub at: POINT,
    pub keys: Mods,
    pub mode: Mode,
}

/// Menu messages still belong to the surface. A modal verb must not
/// disable the mounted surface or its Explorer parent.
pub(crate) struct Host<'a> {
    pub preview: &'a shell::view::Preview,
    pub dialog_owner: HWND,
}

struct Native {
    popup: Popup,
    empty: Option<catalog::EmptyBin>,
    layout: Option<Rc<layout::Layout>>,
    context: IContextMenu,
    // Drop the popup and provider before destroying their in-process view.
    desktop: Option<original::Desktop>,
    preview: Option<HWND>,
    count: u32,
    flags: u32,
}

impl Native {
    fn bind(
        req: &Request<'_>,
        preview: &shell::view::Preview,
        validate: &dyn Fn() -> HostResult<()>,
        report: &mut Report,
    ) -> HostResult<Self> {
        if !req.items.is_empty() {
            report.source = "selection";
            let names: Vec<_> = req.items.iter().map(|i| i.source.clone()).collect();
            return Self::query(req, shell::context(&names, None, req.owner)?).map_err(Into::into);
        }
        let focus = unsafe { GetFocus() };
        enum SourceError {
            Fallback(&'static str),
            Invalid(HostError),
        }
        use SourceError::{Fallback, Invalid};
        let primary = (|| -> Result<Self, SourceError> {
            let (context, embedded) = if req.layer {
                (
                    shell::desktop_background()
                        .map_err(|_| Fallback("desktop_view_unavailable"))?,
                    None,
                )
            } else {
                if crate::session::isolated()
                    && (probe::integration::fail_view(req.owner)
                        || crate::check::operations::force_folder())
                {
                    return Err(Fallback("injected_view_failure"));
                }
                let (host, bg) = preview
                    .background(req.owner, req.dir)
                    .map_err(|_| Fallback("preview_view_unavailable"))?;
                if !bg.columns.name || !bg.columns.kind {
                    return Err(Fallback("sort_columns_unavailable"));
                }
                (bg.menu, Some((host, bg.hwnd, bg.columns)))
            };
            validate().map_err(Invalid)?;
            let mut native =
                Self::query(req, context).map_err(|_| Fallback("view_query_failed"))?;
            let layout = layout::Layout::attach(&native, true, req.layer)
                .map_err(|_| Fallback("view_layout_unverified"))?;
            if let Some((host, hwnd, columns)) = embedded {
                native.preview = Some(hwnd);
                preview
                    .verify(hwnd)
                    .map_err(|_| Fallback("view_invalidated"))?;
                if crate::session::isolated() {
                    probe::integration::view(
                        req.owner,
                        host,
                        hwnd,
                        layout.refresh,
                        columns.name,
                        columns.kind,
                    );
                }
            }
            native.layout = Some(Rc::new(layout));
            Ok(native)
        })();
        validate()?;
        if unsafe { GetFocus() } != focus {
            return Err("菜单宿主已失去焦点".into());
        }
        match primary {
            Ok(menu) => {
                report.source = if req.layer {
                    "desktop_background"
                } else {
                    "view_background"
                };
                return Ok(menu);
            }
            Err(Invalid(e)) => return Err(e),
            Err(Fallback(reason)) => report.source_reason = reason,
        }
        // No UI or command has occurred. Neither an unknown command nor a
        // late failure may fall through here after TrackPopupMenuEx.
        preview.close();
        validate()?;
        report.source = "folder_background";
        report.fallback = true;
        let context = if req.layer {
            shell::desktop_folder_menu(req.owner)?
        } else {
            shell::context(&[], Some(&req.dir.source), req.owner)?
        };
        let mut native = Self::query(req, context)?;
        native.layout = Some(Rc::new(layout::Layout::attach(&native, false, req.layer)?));
        Ok(native)
    }
    fn query(req: &Request<'_>, context: IContextMenu) -> AppResult<Self> {
        Self::query_with_rename(req, context, false)
    }
    fn query_with_rename(
        req: &Request<'_>,
        context: IContextMenu,
        rename: bool,
    ) -> AppResult<Self> {
        let popup = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);

        let mut flags = if req.items.is_empty() {
            CMF_NORMAL
        } else {
            CMF_ITEMMENU
        };
        if rename && req.items.len() == 1 {
            flags |= CMF_CANRENAME;
        }
        if req.keys.shift {
            flags |= CMF_EXTENDEDVERBS;
        }
        let result = unsafe { context.QueryContextMenu(popup.0, 0, FIRST, LAST, flags) };
        result.ok().map_err(error)?;
        let count = result.0 as u32 & 0xffff;
        if count == 0 || count > LAST {
            return Err("Shell 未提供有效的菜单命令".into());
        }
        Ok(Self {
            popup,
            empty: None,
            layout: None,
            context,
            desktop: None,
            preview: None,
            count,
            flags,
        })
    }
    fn offset(&self, id: u32) -> AppResult<u32> {
        id.checked_sub(FIRST)
            .filter(|offset| *offset < self.count)
            .ok_or_else(|| "Shell 返回了菜单范围外的命令".into())
    }
    fn default_open(&self, offset: u32) -> bool {
        let id = unsafe { GetMenuDefaultItem(self.popup.0, 0, GET_MENU_DEFAULT_ITEM_FLAGS(0)) };
        self.offset(id) == Ok(offset) && catalog::verb(&self.context, offset) == Some("open")
    }
    fn property_verb(&self, owner: HWND) -> AppResult<Verb<'_>> {
        let offset = catalog::property_offset(self)?;
        catalog::verify(self, offset, "properties")?;
        Ok(Verb {
            context: &self.context,
            owner,
            offset,
            origin: Origin::Properties,
        })
    }
    fn track(
        &self,
        req: &Request<'_>,
        policy: Option<&files::Policy>,
        validate: &dyn Fn() -> HostResult<()>,
    ) -> HostResult<Option<Choice>> {
        self.track_inner(req, policy, validate, false)
    }
    fn track_inner(
        &self,
        req: &Request<'_>,
        policy: Option<&files::Policy>,
        validate: &dyn Fn() -> HostResult<()>,
        complete: bool,
    ) -> HostResult<Option<Choice>> {
        let controls = policy
            .map(|p| files::Session::attach(self, p, req.items.is_empty()))
            .transpose()?;
        let owner = req.owner;
        let shared_tail = layout::plain_separator(
            self.popup.0,
            unsafe { GetMenuItemCount(Some(self.popup.0)) } - 1,
        );
        let group = manager::Group::attach(self, req, policy, complete)?;
        let submenu = desktop_submenu::Submenu::attach_if_enabled(
            self.popup.0,
            req,
            policy.is_some_and(|p| p.live),
        )?;
        let filter =
            controls
                .as_ref()
                .zip(policy)
                .filter(|_| !complete)
                .map(|(controls, policy)| {
                    let mut filter = catalog::Filter::new(req, self, group.menu, controls, policy);
                    filter.submenu = submenu;
                    filter
                });
        let route = Rc::new(Routing {
            local: None,
            owner,
            provider: Provider::new(&self.context),
            group: Some(group),
            submenu,
            original: None,
            layout: self.layout.clone(),
            filter: RefCell::new(filter),
            failure: RefCell::default(),
        });
        validate()?;
        probe::start(
            owner,
            self,
            req.at,
            group.menu,
            shared_tail,
            controls.as_ref(),
        )?;
        if crate::session::isolated() {
            probe::integration::begin(
                owner,
                self.popup.0,
                self.layout.as_ref().map_or(&[][..], |l| l.actions()),
            )?;
        }
        let id = route.track(self.popup.0, req.at);
        probe::finish(owner, id)?;
        if req.items.is_empty()
            && crate::session::isolated()
            && let Some(controls) = &controls
        {
            probe::verify_history(self, controls)?;
        }
        if crate::session::isolated() {
            probe::integration::end(owner, id)?;
        }
        if let Some(e) = route.failure.take() {
            return Err(e.into());
        }
        if id != 0
            && route
                .filter
                .borrow()
                .as_ref()
                .is_some_and(|f| !f.allowed(id))
        {
            return Err("隐藏命令不可用".into());
        }
        if let Some(choice) = desktop_submenu::resolve(submenu, self.popup.0, id)? {
            return Ok(Some(choice));
        }
        self.selected(id, controls.as_ref(), Some(group))
            .map_err(Into::into)
    }
    fn selected(
        &self,
        id: u32,
        controls: Option<&files::Session>,
        group: Option<manager::Group>,
    ) -> AppResult<Option<Choice>> {
        if id == 0 {
            return Ok(None);
        }
        if let Some(controls) = controls
            && let Some(choice) = controls.resolve(self, id)?
        {
            return Ok(Some(choice));
        }
        if let Some(group) = group
            && let Some(choice) = group.resolve(self.popup.0, id)?
        {
            return Ok(Some(choice));
        }
        if let Some(layout) = &self.layout {
            if let Some(choice) = layout.command(id, group.ok_or("菜单组无效")?.menu)? {
                return Ok(Some(choice));
            }
        } else {
            // Reject unknown, newly disabled, or multiply claimed selection IDs.
            layout::root_leaf(self.popup.0, id)?;
        }
        let offset = self.offset(id)?;
        Ok(Some(Choice::Native {
            offset,
            verb: "system_verb",
        }))
    }
}

#[derive(Default)]
struct Report {
    original: bool,
    organize: bool,
    dispatch_owner: &'static str,
    stage: &'static str,
    source: &'static str,
    source_reason: &'static str,
    fallback: bool,
    provider: &'static str,
    reason: &'static str,
    command: &'static str,
    count: u8,
    cancelled: bool,
    rows: usize,
    flags: u32,
}

impl Report {
    // A chooser dismissed after dispatch is one call, not a skipped command.
    fn invoke(&mut self, call: impl FnOnce() -> windows::core::Result<()>) -> AppResult<()> {
        self.count = 1;
        self.cancelled = shell::Invocation::from_result(call())? == shell::Invocation::Cancelled;
        Ok(())
    }

    fn invoke_empty(&mut self, call: impl FnOnce() -> windows::core::Result<()>) -> AppResult<()> {
        self.invoke(|| {
            call().map_err(|e| {
                if [E_ABORT, COPYENGINE_E_USER_CANCELLED, COPYENGINE_E_CANCELLED]
                    .contains(&e.code())
                {
                    ERROR_CANCELLED.to_hresult().into()
                } else {
                    e
                }
            })
        })
    }

    fn outcome(&self, ok: bool) -> &'static str {
        match (ok, self.count, self.cancelled) {
            (false, 0, _) => "refused",
            (false, _, _) => "failed_or_unknown",
            (true, 0, _) | (true, _, true) => "cancelled",
            _ => "dispatched",
        }
    }
}

impl Request<'_> {
    pub fn show(
        &self,
        host: Host<'_>,
        operations: &crate::operations::Operations,
        arrangement: Arrangement,
        check: &dyn Fn() -> AppResult<()>,
        execute: impl FnOnce(Action, &Bound) -> HostResult<()>,
    ) -> HostResult<()> {
        crate::settings::menu_scope(catalog::scope(self.items));
        let mut report = Report {
            organize: crate::settings::menu_organization_enabled(),
            dispatch_owner: "none",
            stage: "host",
            source: "none",
            source_reason: "none",
            provider: "none",
            reason: "none",
            command: "none",
            ..Default::default()
        };
        let result = self.dispatch(host, operations, arrangement, check, execute, &mut report);
        if crate::session::isolated() {
            probe::integration::record(self, &report, result.is_ok());
        }
        probe::record(self, &report, result.is_ok());
        let context = match self.items {
            [] => "background",
            [item] if item.version.is_none() => "virtual",
            [item] if item.version.is_some_and(|s| s.is_directory()) => "folder",
            [_] => "item",
            _ => "multi",
        };
        let evidence = probe::evidence();
        let status = if result.is_ok() { "pass" } else { "fail" };
        let outcome = report.outcome(result.is_ok());
        let requested = self.mode.name();
        let renderer = if report.provider == "system_classic" {
            "native"
        } else {
            report.provider
        };
        let rejected = if result.is_err() {
            report.stage
        } else {
            "none"
        };
        println!(
            r#"{{"mode":"{requested}","requested":"{}","provider":"{}","context":"{context}","source":"{}","fallback":{},"source_reason":"{}","extended":{},"reason":"{}","rows":{},"command":"{}","commands":{},"status":"{status}","outcome":"{outcome}","evidence":"{evidence}","renderer":"{renderer}","organize":{},"original":{},"dispatch_owner":"{}","refusal_stage":"{rejected}"}}"#,
            self.mode.name(),
            report.provider,
            report.source,
            report.fallback,
            report.source_reason,
            self.keys.shift,
            report.reason,
            report.rows,
            report.command,
            report.count,
            report.organize,
            report.original,
            report.dispatch_owner
        );
        result
    }

    // A disconnected desktop is not a file target. Keep just the local
    // display controls, without binding a Shell menu or probing the clipboard.
    fn local_view(
        &self,
        arrangement: &Arrangement,
        check: &dyn Fn() -> AppResult<()>,
        report: &mut Report,
    ) -> AppResult<Option<Choice>> {
        use crate::model::LayoutAction as A;
        let mut rows = vec![];
        let mut choices = vec![];
        for item in &arrangement.entries {
            if matches!(item.action, Action::Layout(A::Visible | A::Reset)) {
                choices.push(Choice::Application(item.action));
                rows.push(presenter::Row {
                    label: item.title.into(),
                    enabled: item.enabled,
                    checked: item.checked,
                    command: Some(rows.len()),
                    ..Default::default()
                });
            }
        }
        choices.push(Choice::Application(Action::Refresh));
        rows.push(presenter::Row {
            label: shortcuts::REFRESH.title.into(),
            accelerator: shortcuts::REFRESH.key,
            enabled: true,
            command: Some(rows.len()),
            ..Default::default()
        });
        let mut catalog = Catalog::default();
        catalog.choices = choices;
        let management = catalog.management(rows, false);
        let rows = [management];
        let choices = &catalog.choices;
        report.source = "offline_background";
        report.rows = rows.len();
        report.provider = self.mode.name();
        let valid = || check().is_ok();
        let selected = if let Some(style) = presenter::Style::for_mode(self.mode) {
            if let Some((expected, png)) = probe::plan() {
                let id = expected
                    .map(|tag| {
                        choices
                            .iter()
                            .position(|c| c.tag() == tag)
                            .ok_or("离线视图缺少预定命令")
                    })
                    .transpose()?;
                presenter::exercise(self.owner, self.at, &rows, style, &valid, id, &png)?
            } else {
                presenter::show(self.owner, self.at, &rows, style, &valid)?
            }
        } else {
            report.provider = "system_classic";
            unsafe {
                let popup = manager::local(&rows)?;
                check()?;
                let id = TrackPopupMenuEx(
                    popup.0,
                    (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                    self.at.x,
                    self.at.y,
                    self.owner,
                    None,
                )
                .0 as usize;
                id.checked_sub(1)
            }
        };
        selected
            .map(|i| {
                choices
                    .get(i)
                    .copied()
                    .filter(|_| manager::enabled(&rows, i))
                    .ok_or_else(|| "离线操作失效".into())
            })
            .transpose()
    }

    fn popup_verb<'a>(&'a self, shell: &'a Native, owner: HWND, offset: u32) -> Verb<'a> {
        // Opening Shift reveals extended verbs. Only modifiers held at
        // selection may change what a verb (notably Delete) does.
        let keys = unsafe {
            Mods {
                ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0,
                shift: GetKeyState(VK_SHIFT.0 as i32) < 0,
            }
        };
        Verb {
            context: &shell.context,
            owner,
            offset,
            origin: Origin::Popup {
                at: self.at,
                keys,
                dir: self.dir,
                items: self.items,
            },
        }
    }

    // Explicit navigation bypasses organization and renderer preferences,
    // never the desktop authority check.
    fn use_original(
        &self,
        live: bool,
        isolated: bool,
        organize: bool,
        explicit: bool,
    ) -> AppResult<bool> {
        if self.layer && (!live || isolated) {
            return Err("受限窗口不能访问真实桌面菜单".into());
        }
        Ok(self.layer && (explicit || (self.mode == Mode::Native && !organize)))
    }

    fn confirm_empty(
        &self,
        native: &Native,
        operations: &crate::operations::Operations,
        dialog_owner: HWND,
        validate: &dyn Fn() -> HostResult<()>,
        report: &mut Report,
    ) -> HostResult<()> {
        files::verify_empty(native, self, operations, shell::recycle::occupied)?;
        validate()?;
        // Keep Windows' confirmation and progress UI. Never invoke
        // the extension's offset, pass modifiers or retry on failure.
        report
            .invoke_empty(|| shell::invoke::empty_bin(dialog_owner))
            .map_err(Into::into)
    }

    fn present(
        &self,
        catalog: &mut Catalog,
        shell: &Native,
        policy: &files::Policy,
        validate: &dyn Fn() -> HostResult<()>,
        check: &dyn Fn() -> AppResult<()>,
        report: &mut Report,
    ) -> HostResult<Option<usize>> {
        let style = presenter::Style::for_mode(self.mode);
        report.rows = catalog.rows.len();
        validate()?;
        report.provider = self.mode.name();
        let valid = || check().is_ok();
        let rows = std::mem::take(&mut catalog.rows);
        let plan = if let Some((expected, png)) = probe::plan() {
            let enabled = |action| {
                catalog
                    .choices
                    .iter()
                    .position(|&c| c == Choice::Application(action))
                    .map(|id| manager::enabled(&rows, id))
            };
            use crate::operations::Command;
            crate::operations::observe::menu_state(
                enabled(Action::File(Command::Paste)),
                enabled(Action::File(Command::PasteLink)),
                enabled(Action::Layout(crate::model::LayoutAction::Undo))
                    .or_else(|| enabled(Action::File(Command::Undo)))
                    .unwrap_or(false),
            );
            let target = expected
                .map(|tag| {
                    catalog
                        .choices
                        .iter()
                        .position(|c| c.tag() == tag)
                        .ok_or_else(|| format!("缺少可执行命令 {tag}"))
                })
                .transpose()?;
            Some((target, png))
        } else {
            None
        };
        let selected = {
            // A provider may pump window messages. Move the exclusive reference
            // out of the cell, refusing reentry without a live RefCell borrow.
            let source = std::cell::Cell::new(Some(catalog));
            let load = |index| {
                validate()?;
                let catalog = source.take().ok_or("子菜单正在加载")?;
                let result = catalog.load(index, self, shell, policy);
                source.set(Some(catalog));
                validate()?;
                result.map_err(HostError::from)
            };
            let close = |index| {
                let catalog = source.take().ok_or("子菜单正在加载")?;
                let result = catalog.close(index);
                source.set(Some(catalog));
                result
            };
            let local = |index, trigger| {
                let catalog = source.take().ok_or("子菜单正在加载")?;
                let result = catalog.local(index, self, shell, trigger, validate);
                source.set(Some(catalog));
                result
            };
            let _restore = RestoreRoute(ROUTE.replace(None));
            #[cfg(test)]
            let matrix = crate::check::operations::matrix_rule();
            #[cfg(test)]
            if let Some(grouped) = matrix {
                if !crate::session::isolated() || self.layer || policy.live {
                    return Err("文件矩阵仅限隔离预览".into());
                }
                if rows.iter().any(|r| r.folder && !r.children.is_empty()) != grouped {
                    return Err("文件矩阵整理分组状态不符".into());
                }
            }
            match (style, &plan) {
                #[cfg(test)]
                (None, Some((Some(target), png))) if matrix == Some(true) => {
                    report.provider = "system_classic";
                    let mut path = Vec::new();
                    if !presenter::route(&rows, *target, &mut path) {
                        return Err("文件矩阵未找到可用目标".into());
                    }
                    probe::grouped::drive_checked(
                        self.owner,
                        &path,
                        Some(png),
                        false,
                        false,
                        None,
                        || {
                            mirror::show_hosted(
                                shell.popup_host(self, validate),
                                self.at,
                                &rows,
                                &load,
                                &close,
                            )
                        },
                    )?
                }
                (None, _) => {
                    report.provider = "system_classic";
                    mirror::show_hosted(
                        shell.popup_host(self, validate),
                        self.at,
                        &rows,
                        &load,
                        &close,
                    )?
                }
                (Some(style), Some((target, png))) => presenter::exercise_session(
                    self.owner, self.at, &rows, style, &valid, *target, png, &load, &close,
                )?,
                (Some(style), None) => presenter::show_session(
                    self.owner, self.at, &rows, style, &valid, &load, &close, &local,
                )?,
            }
        };
        if plan.is_some_and(|(target, _)| target != selected) {
            return Err("检查返回非预定选择，拒绝执行".into());
        }
        Ok(selected)
    }

    fn dispatch(
        &self,
        host: Host<'_>,
        operations: &crate::operations::Operations,
        arrangement: Arrangement,
        check: &dyn Fn() -> AppResult<()>,
        execute: impl FnOnce(Action, &Bound) -> HostResult<()>,
        report: &mut Report,
    ) -> HostResult<()> {
        let Host {
            preview,
            dialog_owner,
        } = host;
        check()?;
        if self.items.is_empty() && !self.dir.valid() {
            preview.close();
            let Some(choice) = self.local_view(&arrangement, check, report)? else {
                return Ok(());
            };
            check()?;
            if crate::session::isolated() {
                probe::permit(choice)?;
            }
            let Choice::Application(action) = choice else {
                return Err("离线命令不支持文件操作".into());
            };
            report.command = choice.tag();
            report.dispatch_owner = "host";
            report.count = 1;
            execute(action, self.dir)?;
            return Ok(());
        }
        let validate = || {
            check()?;
            self.dir.validate()?;
            self.items.iter().try_for_each(Bound::validate)
        };
        validate()?;
        let _lease = if self.layer {
            None
        } else {
            Some(self.dir.lock_directory()?)
        };
        let organize = crate::settings::has_menu_rules(catalog::scope(self.items));
        if self.use_original(
            operations.live(),
            crate::session::isolated(),
            organize,
            false,
        )? {
            return self.original(
                original::CommandHost {
                    dialog_owner,
                    operations,
                    arrangement: &arrangement,
                },
                &validate,
                execute,
                report,
            );
        }
        if self.layer {
            let focus = unsafe { GetFocus() };
            let verify = || {
                validate()?;
                if unsafe { GetFocus() } != focus {
                    return Err("菜单宿主已失去焦点".into());
                }
                Ok(())
            };
            let policy = files::Policy::shell(arrangement);
            let rename = self.items.len() == 1
                && operations.available(crate::operations::Command::Rename, self.items, self.dir);
            let mut shell =
                Native::query_original(self, rename, Some(policy.view.current), report, &verify)?;
            report.flags = shell.flags;
            report.stage = "projection";
            files::prepare_bin(&mut shell, self, operations, shell::recycle::occupied)?;
            shell.verify_desktop()?;
            verify()?;
            let mut catalog = Catalog::session(self, &shell, &policy)?;
            verify()?;
            let Some(id) = self.present(&mut catalog, &shell, &policy, &validate, check, report)?
            else {
                return Ok(());
            };
            report.stage = "selection";
            verify()?;
            let pick = catalog.finish(&shell, id)?;
            verify()?;
            let host = original::CommandHost {
                dialog_owner,
                operations,
                arrangement: &policy.view,
            };
            if matches!(pick, original::Pick::Host(Choice::System)) {
                drop(shell);
                verify()?;
                report.reason = "explicit_system";
                return self.original(host, &verify, execute, report);
            }
            return self.finish_session(shell, Some(pick), host, &verify, execute, report);
        }
        report.stage = "legacy";
        let mut shell = Native::bind(self, preview, &validate, report)?;
        catalog::census(&shell, self)?;
        files::prepare_bin(&mut shell, self, operations, shell::recycle::occupied)?;
        let policy = files::Policy::new(self, operations, arrangement);
        if let Some(layout) = &shell.layout {
            layout.configure(&policy.view)?;
        }
        let child = std::cell::Cell::new(shell.preview);
        let validate = || {
            validate()?;
            if let Some(hwnd) = child.get() {
                preview.verify(hwnd)?;
            }
            check().map_err(HostError::from)
        };
        report.flags = shell.flags;
        validate()?;
        // Keep a borrowed Shell tree alive until its command has been
        // revalidated and invoked. On explicit navigation tear it down
        // before querying a fresh, unfiltered native menu.
        let mut projection = None;
        // Preserve the original provider-owned HMENU when no layout is
        // configured. A grouped native popup is only a Windows rendering
        // of the same verified projection as the other two styles.
        let style = presenter::Style::for_mode(self.mode);
        let choice = if style.is_none() && !organize {
            report.provider = "system_classic";
            let selected = shell.track(self, Some(&policy), &validate)?;
            report.rows = unsafe { GetMenuItemCount(Some(shell.popup.0)) }.max(0) as usize;
            selected
        } else {
            let mut catalog = Catalog::new(self, &shell, &policy)?;
            let selected = self.present(&mut catalog, &shell, &policy, &validate, check, report)?;
            if let Some(id) = selected {
                validate()?;
                let choice = catalog.resolve(&shell, id)?;
                projection = Some((catalog, id));
                Some(choice)
            } else {
                None
            }
        };
        let choice = if matches!(choice, Some(Choice::System)) {
            drop(projection.take());
            drop(shell);
            validate()?;
            report.provider = "system_classic";
            report.reason = "explicit_system";
            shell = Native::bind(self, preview, &validate, report)?;
            child.set(shell.preview);
            files::prepare_bin(&mut shell, self, operations, shell::recycle::occupied)?;
            if let Some(layout) = &shell.layout {
                layout.configure(&policy.view)?;
            }
            validate()?;
            let selected = shell.track_inner(self, Some(&policy), &validate, true)?;
            report.rows = unsafe { GetMenuItemCount(Some(shell.popup.0)) }.max(0) as usize;
            selected
        } else {
            choice
        };
        let Some(choice) = choice else {
            return Ok(());
        };
        report.command = choice.tag();
        report.dispatch_owner = if matches!(choice, Choice::Application(_) | Choice::ExitDesktop) {
            "host"
        } else {
            "shell"
        };
        validate()?;
        if crate::session::isolated() {
            probe::permit(choice)?;
        }
        match choice {
            Choice::User(_) => return Err("预览不能启动用户菜单项".into()),
            Choice::System => return Err("重复的系统菜单请求".into()),
            Choice::ExitDesktop => {
                drop(projection);
                drop(shell);
                validate()?;
                report.count = 1;
                desktop_submenu::exit(self, operations.live())?;
            }
            Choice::Application(action) => {
                drop(projection);
                drop(shell);
                validate()?;
                if let Action::Shelf(command) = action
                    && !manager::shelf_items(self, operations.live())
                        .iter()
                        .any(|row| row.action == command)
                {
                    return Err("收纳命令已不可用".into());
                }
                report.count = 1;
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let (action, dir) = action
                    .menu_target(self.dir, self.items, shift, crate::command::is_directory)
                    .ok_or("粘贴位置已改变")?;
                execute(action, dir)?;
            }
            Choice::EmptyBin => {
                catalog::EmptyBin::verify(&shell)?;
                self.confirm_empty(&shell, operations, dialog_owner, &validate, report)?;
            }
            Choice::OpenWith => {
                report.invoke(|| shell::invoke::open_with(dialog_owner, &self.items[0]))?;
            }
            Choice::Native { offset, .. } => {
                let _locks = if crate::session::isolated() {
                    if !shell.default_open(offset) {
                        return Err("拒绝非默认的见证命令".into());
                    }
                    let [item] = self.items else {
                        return Err("检查拒绝非单选命令".into());
                    };
                    crate::fixture::witness::gate(&item.source)?
                } else {
                    Vec::new()
                };
                let command = self.popup_verb(&shell, dialog_owner, offset);
                validate()?;
                files::guard(&shell, offset, &policy)?;
                if let Some((catalog, index)) = &projection
                    && catalog.resolve(&shell, *index)? != choice
                {
                    return Err("系统命令绑定已改变".into());
                }
                validate()?;
                probe::command(self.owner, command.mask())?;

                report.invoke(|| command.invoke())?;
            }
        }
        Ok(())
    }
}

pub(crate) fn properties(
    owner: HWND,
    items: &[Bound],
    dir: &Bound,
    check: &dyn Fn() -> AppResult<()>,
) -> HostResult<()> {
    if items.is_empty() {
        return Ok(());
    }
    items.iter().try_for_each(Bound::validate)?;
    let names = items.iter().map(|i| i.source.clone()).collect::<Vec<_>>();
    let req = Request {
        owner,
        items,
        dir,
        layer: false,
        at: POINT::default(),
        keys: Mods::default(),
        mode: Mode::Native,
    };
    let shell = Native::query(&req, shell::context(&names, None, owner)?)?;
    let command = shell.property_verb(owner)?;
    items.iter().try_for_each(Bound::validate)?;
    check()?;
    if crate::session::isolated() {
        return Err("隔离检查不打开属性窗口".into());
    }
    command.invoke().map_err(error).map_err(Into::into)
}

#[test]
fn open_cancel_menu_records_one_dispatch_and_only_explicit_cancellation() {
    use windows::core::HRESULT;

    let cancelled = HRESULT(0x800704C7u32 as i32);
    assert_eq!(cancelled, ERROR_CANCELLED.to_hresult());
    let mut report = Report::default();
    assert_eq!(report.outcome(false), "refused");
    assert_eq!(report.outcome(true), "cancelled");
    assert_eq!(report.count, 0);
    for (hr, expected) in [
        (cancelled, "cancelled"),
        (S_OK, "dispatched"),
        (E_ACCESSDENIED, "failed_or_unknown"),
        (E_ABORT, "failed_or_unknown"),
    ] {
        report = Report::default();
        let mut calls = 0;
        let result = report.invoke(|| {
            calls += 1;
            hr.ok()
        });
        assert_eq!((calls, report.count), (1, 1));
        assert_eq!(report.outcome(result.is_ok()), expected);
        if expected == "failed_or_unknown" {
            assert_eq!(result.unwrap_err(), error(hr.into()));
        }
    }
}
