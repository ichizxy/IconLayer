use super::*;
use windows::core::{GUID, IUnknownImpl, PWSTR};
impl Site_Impl {
    fn active(&self, view: Option<&IShellView>) -> Option<u64> {
        let (identity, revision) = {
            let state = self.0.try_borrow().ok()?;
            if state.closed || !state.parent.valid() {
                return None;
            }
            (state.active.clone()?, state.revision)
        };
        identity.accepts(view?).then_some(revision)
    }
    fn rejected(&self) {
        if let Ok(mut state) = self.0.try_borrow_mut() {
            state.stats.rejected_callbacks = state.stats.rejected_callbacks.saturating_add(1);
        }
    }
}
impl IServiceProvider_Impl for Site_Impl {
    fn QueryService(
        &self,
        service: *const GUID,
        iid: *const GUID,
        output: *mut *mut std::ffi::c_void,
    ) -> windows::core::Result<()> {
        if output.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *output = std::ptr::null_mut();
        }
        if service.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        // SID_SExplorerBrowserFrame is IID_ICommDlgBrowser in the SDK.
        let supported = unsafe {
            *service == ICommDlgBrowser::IID
                && [
                    ICommDlgBrowser::IID,
                    ICommDlgBrowser2::IID,
                    ICommDlgBrowser3::IID,
                ]
                .contains(&*iid)
        };
        if !supported {
            return Err(E_NOINTERFACE.into());
        }
        {
            let mut state = self.0.borrow_mut();
            state.stats.service_queries = state.stats.service_queries.saturating_add(1);
        }
        // SAFETY: COM supplies valid GUID/output storage; query transfers a new ref.
        unsafe { self.to_interface::<IUnknown>().query(iid, output).ok() }
    }
}
impl ICommDlgBrowser_Impl for Site_Impl {
    fn OnDefaultCommand(&self, view: Ref<IShellView>) -> windows::core::Result<()> {
        let Some(revision) = self.active(view.as_ref()) else {
            self.rejected();
            return Ok(());
        };
        // Capture the selection object now, resolve it later without a State borrow.
        // Always consume the command: a bridge error must not open via a fallback.
        let data = unsafe {
            view.as_ref()
                .unwrap()
                .GetItemObject::<IDataObject>(SVGIO_SELECTION)
        };
        let notify = {
            let mut state = self.0.borrow_mut();
            if state.closed || state.revision != revision {
                return Ok(());
            }
            state.stats.default_commands = state.stats.default_commands.saturating_add(1);
            match data {
                Ok(data) if state.opens.len() < OPEN_LIMIT => {
                    state.opens.push_back((revision, data))
                }
                Ok(data) => {
                    state.error = Some("打开请求过多，请稍后重试".into());
                    drop(state);
                    drop(data);
                    let notify = self.0.borrow_mut().schedule();
                    if let Some(notify) = notify {
                        notify();
                    }
                    return Ok(());
                }
                Err(error) => state.error = Some(format!("无法读取原生选择：{error}")),
            }
            state.schedule()
        };
        if let Some(notify) = notify {
            notify();
        }
        Ok(())
    }
    fn OnStateChange(&self, view: Ref<IShellView>, change: u32) -> windows::core::Result<()> {
        let Some(revision) = self.active(view.as_ref()) else {
            self.rejected();
            return Ok(());
        };
        let notify = {
            let mut state = self.0.borrow_mut();
            if state.closed || state.revision != revision {
                return Ok(());
            }
            match change {
                CDBOSC_SELCHANGE => {
                    state.dirty = true;
                    state.stats.selection_changes = state.stats.selection_changes.saturating_add(1);
                }
                CDBOSC_SETFOCUS => state.focused = Some(true),
                CDBOSC_KILLFOCUS => state.focused = Some(false),
                _ => return Ok(()),
            }
            state.schedule()
        };
        if let Some(notify) = notify {
            notify();
        }
        Ok(())
    }
    fn IncludeObject(
        &self,
        _: Ref<IShellView>,
        _: *const Common::ITEMIDLIST,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}
impl ICommDlgBrowser2_Impl for Site_Impl {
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
        Ok(CDB2GVF_NOINCLUDEITEM)
    }
}
impl ICommDlgBrowser3_Impl for Site_Impl {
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
impl IExplorerBrowserEvents_Impl for Site_Impl {
    fn OnNavigationPending(&self, _: *const Common::ITEMIDLIST) -> windows::core::Result<()> {
        let state = self.0.borrow();
        if state.closed || !state.parent.valid() || state.active.is_some() {
            Err(E_ACCESSDENIED.into())
        } else {
            Ok(())
        }
    }
    fn OnViewCreated(&self, view: Ref<IShellView>) -> windows::core::Result<()> {
        let unavailable = {
            let state = self.0.borrow();
            state.closed || !state.parent.valid()
        };
        if unavailable {
            return Err(E_ACCESSDENIED.into());
        }
        let identity = Identity::new(view.as_ref().ok_or(E_POINTER)?)
            .map_err(|_| windows::core::Error::from(E_FAIL))?;
        let (old, pending, notify) = {
            let mut state = self.0.borrow_mut();
            state.revision = state.revision.checked_add(1).ok_or(E_FAIL)?;
            let old = state.active.replace(Rc::new(identity));
            let pending = std::mem::take(&mut state.opens);
            state.dirty = true;
            (old, pending, state.schedule())
        };
        drop(old);
        drop(pending);
        if let Some(notify) = notify {
            notify();
        }
        Ok(())
    }
    fn OnNavigationComplete(&self, _: *const Common::ITEMIDLIST) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnNavigationFailed(&self, _: *const Common::ITEMIDLIST) -> windows::core::Result<()> {
        Ok(())
    }
}
