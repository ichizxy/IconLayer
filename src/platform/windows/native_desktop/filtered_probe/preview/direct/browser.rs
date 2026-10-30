//! Read-only host for our own default Shell view, with no navigation or writes.
use super::*;
use windows::Win32::{System::Ole::*, UI::Controls::TBBUTTON};

#[implement(IShellBrowser, ICommDlgBrowser3, Agile = false)]
pub(super) struct Browser {
    pub parent: HWND,
    pub folder: IShellFolder,
    pub state: Arc<State>,
}
impl IOleWindow_Impl for Browser_Impl {
    fn GetWindow(&self) -> windows::core::Result<HWND> {
        Ok(self.parent)
    }
    fn ContextSensitiveHelp(&self, _: windows::core::BOOL) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl IShellBrowser_Impl for Browser_Impl {
    fn InsertMenusSB(&self, _: HMENU, _: *mut OLEMENUGROUPWIDTHS) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetMenuSB(&self, _: HMENU, _: isize, _: HWND) -> windows::core::Result<()> {
        Ok(())
    }
    fn RemoveMenusSB(&self, _: HMENU) -> windows::core::Result<()> {
        Ok(())
    }
    fn SetStatusTextSB(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn EnableModelessSB(&self, _: windows::core::BOOL) -> windows::core::Result<()> {
        Ok(())
    }
    fn TranslateAcceleratorSB(&self, _: *const MSG, _: u16) -> windows::core::Result<()> {
        Err(S_FALSE.into())
    }
    fn BrowseObject(&self, _: *const ITEMIDLIST, _: u32) -> windows::core::Result<()> {
        Err(E_ACCESSDENIED.into())
    }
    fn GetViewStateStream(&self, _: u32) -> windows::core::Result<IStream> {
        Err(E_NOTIMPL.into())
    }
    fn GetControlWindow(&self, _: u32) -> windows::core::Result<HWND> {
        Err(E_NOTIMPL.into())
    }
    fn SendControlMsg(
        &self,
        _: u32,
        _: u32,
        _: WPARAM,
        _: LPARAM,
        _: *mut LRESULT,
    ) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryActiveShellView(&self) -> windows::core::Result<IShellView> {
        Err(E_NOINTERFACE.into())
    }
    fn OnViewWindowActive(&self, _: Ref<IShellView>) -> windows::core::Result<()> {
        Ok(())
    }
    fn SetToolbarItems(&self, _: *const TBBUTTON, _: u32, _: u32) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl ICommDlgBrowser_Impl for Browser_Impl {
    fn OnDefaultCommand(&self, _: Ref<IShellView>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnStateChange(&self, _: Ref<IShellView>, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn IncludeObject(
        &self,
        _: Ref<IShellView>,
        child: *const ITEMIDLIST,
    ) -> windows::core::Result<()> {
        if child.is_null() {
            return Err(E_POINTER.into());
        }
        let item: IShellItem = unsafe { SHCreateItemWithParent(None, &self.folder, child)? };
        let text = Text(unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)? });
        let name = unsafe { text.0.to_string()? }.to_lowercase();
        self.state.calls.fetch_add(1, Ordering::Relaxed);
        if name.starts_with("::{") {
            self.state
                .namespace_seen
                .lock()
                .map_err(|_| E_FAIL)?
                .insert(name.clone());
        }
        let allowed = self.state.included.lock().map_err(|_| E_FAIL)?;
        if allowed.as_ref().is_some_and(|set| set.contains(&name)) {
            Ok(())
        } else {
            Err(S_FALSE.into())
        }
    }
}
impl ICommDlgBrowser2_Impl for Browser_Impl {
    fn Notify(&self, _: Ref<IShellView>, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn GetDefaultMenuText(
        &self,
        _: Ref<IShellView>,
        _: PWSTR,
        _: i32,
    ) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetViewFlags(&self) -> windows::core::Result<u32> {
        Ok(CDB2GVF_SHOWALLFILES | CDB2GVF_NOSELECTVERB)
    }
}
impl ICommDlgBrowser3_Impl for Browser_Impl {
    fn OnColumnClicked(&self, _: Ref<IShellView>, _: i32) -> windows::core::Result<()> {
        Ok(())
    }
    fn GetCurrentFilter(&self, _: PWSTR, _: i32) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnPreViewCreated(&self, _: Ref<IShellView>) -> windows::core::Result<()> {
        Ok(())
    }
}
