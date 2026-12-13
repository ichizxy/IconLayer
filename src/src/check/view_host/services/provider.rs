//! Deliberately small, STA-local service surface. No query is forwarded to
//! the consumer, the installed site's predecessor or another service chain.
use super::*;
use std::{cell::RefCell, collections::BTreeMap, rc::Weak};
use windows::Win32::UI::Shell::{
    SID_SCommDlgBrowser as DIALOG_BROWSER, SID_SInPlaceBrowser as IN_PLACE_BROWSER,
    SID_STopLevelBrowser as TOP_BROWSER,
};
use windows::core::GUID;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::check) enum Phase {
    Control,
    Install,
    Caller,
    Validate,
    Query,
    Inspect,
    Popup,
    Restore,
    RevokedControl,
}

type Calls = BTreeMap<(Phase, &'static str, &'static str, bool), usize>;

pub(super) struct Target {
    pub phase: Cell<Phase>,
    pub live: Cell<bool>,
    busy: Cell<bool>,
    gate: Rc<Gate>,
    browser: IShellBrowser,
    folder: IFolderView,
    folder2: IFolderView2,
    calls: RefCell<Calls>,
}

impl Target {
    pub fn new(host: &Host) -> AppResult<Rc<Self>> {
        let folder2 = host.current()?;
        Ok(Rc::new(Self {
            phase: Cell::new(Phase::Control),
            live: Cell::new(true),
            busy: Cell::new(false),
            gate: host.browser.gate.clone(),
            browser: host.browser.control.cast().map_err(hr)?,
            folder: folder2.cast().map_err(hr)?,
            folder2,
            calls: RefCell::default(),
        }))
    }

    pub fn provider(self: &Rc<Self>) -> IServiceProvider {
        Provider {
            target: Rc::downgrade(self),
            thread: unsafe { GetCurrentThreadId() },
        }
        .into()
    }

    pub fn report(&self) {
        let calls = self.calls.borrow();
        let mut rows = Vec::new();
        let mut query = 0;
        let mut popup = 0;
        for (&(phase, sid, iid, ok), &count) in calls.iter() {
            if phase == Phase::Query {
                query += count
            }
            if phase == Phase::Popup {
                popup += count
            }
            let code = if ok { S_OK } else { E_NOINTERFACE };
            rows.push(format!(r#"{{"phase":"{phase:?}","service":"{sid}","iid":"{iid}","hr":"0x{:08x}","count":{count}}}"#,code.0));
        }
        println!(
            r#"{{"menu_query_service_calls":{query},"popup_service_calls":{popup},"provider_calls":[{}]}}"#,
            rows.join(",")
        );
    }
}

// SDK ShObjIdl_core.h defines SID_SFolderView as IID_IFolderView, and
// SID_SExplorerBrowserFrame as IID_ICommDlgBrowser. A service isn't an IID.
pub(super) fn service_name(sid: GUID) -> &'static str {
    match sid {
        TOP_BROWSER => "SID_STopLevelBrowser",
        IFolderView::IID => "SID_SFolderView",
        IN_PLACE_BROWSER => "SID_SInPlaceBrowser",
        ICommDlgBrowser::IID => "SID_SExplorerBrowserFrame",
        DIALOG_BROWSER => "SID_SCommDlgBrowser",
        IShellBrowser::IID => "SID_SShellBrowser",
        IShellFolderViewCB::IID => "SID_ShellFolderViewCB",
        INewMenuClient::IID => "SID_SNewMenuClient",
        IHandlerActivationHost::IID => "SID_SHandlerActivationHost",
        IProfferService::IID => "SID_SProfferService",
        id if id == SID_SCommandBarState => "SID_SCommandBarState",
        id if id == SID_STopWindow => "SID_STopWindow",
        _ => "other",
    }
}

fn iid_name(iid: GUID) -> &'static str {
    match iid {
        IShellBrowser::IID => "IShellBrowser",
        IFolderView::IID => "IFolderView",
        IFolderView2::IID => "IFolderView2",
        IShellView::IID => "IShellView",
        IUnknown::IID => "IUnknown",
        IServiceProvider::IID => "IServiceProvider",
        ICommDlgBrowser::IID => "ICommDlgBrowser",
        ICommDlgBrowser2::IID => "ICommDlgBrowser2",
        ICommDlgBrowser3::IID => "ICommDlgBrowser3",
        IColumnManager::IID => "IColumnManager",
        IShellFolderView::IID => "IShellFolderView",
        IShellFolderViewCB::IID => "IShellFolderViewCB",
        IShellView2::IID => "IShellView2",
        IShellView3::IID => "IShellView3",
        IFolderViewOptions::IID => "IFolderViewOptions",
        IFolderViewSettings::IID => "IFolderViewSettings",
        IObjectWithSelection::IID => "IObjectWithSelection",
        IShellItemArray::IID => "IShellItemArray",
        IShellFolder::IID => "IShellFolder",
        IShellFolder2::IID => "IShellFolder2",
        IContextMenuSite::IID => "IContextMenuSite",
        IExplorerBrowser::IID => "IExplorerBrowser",
        INewMenuClient::IID => "INewMenuClient",
        IHandlerActivationHost::IID => "IHandlerActivationHost",
        IProfferService::IID => "IProfferService",
        windows::Win32::System::Ole::IOleWindow::IID => "IOleWindow",
        _ => "other",
    }
}

#[implement(IServiceProvider, Agile = false)]
struct Provider {
    target: Weak<Target>,
    thread: u32,
}

impl IServiceProvider_Impl for Provider_Impl {
    fn QueryService(
        &self,
        sid: *const GUID,
        iid: *const GUID,
        out: *mut *mut std::ffi::c_void,
    ) -> windows::core::Result<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *out = ptr::null_mut() };
        if sid.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        if unsafe { GetCurrentThreadId() } != self.thread {
            return Err(RPC_E_WRONG_THREAD.into());
        }
        let Some(target) = self.target.upgrade() else {
            return Err(E_NOINTERFACE.into());
        };
        let (sid, iid) = unsafe { (*sid, *iid) };
        let value =
            if target.live.get() && !target.gate.rejected.get() && !target.busy.replace(true) {
                // Transfer exactly one AddRef on success. No COM queries under
                // the statistics borrow; reentrant requests fail closed.
                let value = match (sid, iid) {
                    (TOP_BROWSER, IShellBrowser::IID) => target.browser.clone().into_raw(),
                    (IFolderView::IID, IFolderView::IID) => target.folder.clone().into_raw(),
                    (IFolderView::IID, IFolderView2::IID) => target.folder2.clone().into_raw(),
                    _ => ptr::null_mut(),
                };
                target.busy.set(false);
                value
            } else {
                ptr::null_mut()
            };
        let key = (
            target.phase.get(),
            service_name(sid),
            iid_name(iid),
            !value.is_null(),
        );
        *target.calls.borrow_mut().entry(key).or_default() += 1;
        if value.is_null() {
            return Err(E_NOINTERFACE.into());
        }
        unsafe { *out = value };
        Ok(())
    }
}

#[test]
fn service_and_interface_names_are_distinct() {
    assert_eq!(
        service_name(ICommDlgBrowser::IID),
        "SID_SExplorerBrowserFrame"
    );
    assert_ne!(
        service_name(ICommDlgBrowser::IID),
        service_name(SID_SCommDlgBrowser)
    );
    assert_eq!(service_name(IFolderView::IID), "SID_SFolderView");
    assert_eq!(iid_name(IFolderView::IID), "IFolderView");
    assert_eq!(service_name(GUID::zeroed()), "other");
}
