//! Shell produces the outgoing data object. A completion receipt is advisory
//! to this app; it must never cause another delete from the source side.
use super::{Lease, Result, TRANSFER, data};
use crate::desktop::Pidl;
use std::{cell::Cell, ffi::c_void};
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, E_POINTER, S_OK,
        },
        System::{Com::*, Ole::*, SystemServices::*},
        UI::Shell::*,
    },
    core::{BOOL, HRESULT, IUnknown, Interface, Ref, implement},
};

pub(super) fn payload(items: &[IShellItem]) -> Result<(IDataObject, DROPEFFECT)> {
    if items.is_empty() || items.len() > 8192 {
        return Err("拖放需要 1–8192 个 Shell 项目".into());
    }
    let mut allowed = TRANSFER;
    let pidls = items
        .iter()
        .map(|item| {
            if !unsafe { item.GetAttributes(SFGAO_FILESYSTEM)? }.contains(SFGAO_FILESYSTEM) {
                // Namespace objects can be linked, but cannot be moved out of
                // their provider or copied as files.
                allowed = DROPEFFECT_LINK;
            }
            Ok(Pidl(unsafe { SHGetIDListFromObject(item)? }))
        })
        .collect::<Result<Vec<_>>>()?;
    let pointers: Vec<_> = pidls.iter().map(|p| p.0.cast_const()).collect();
    let inner = unsafe {
        SHCreateShellItemArrayFromIDLists(&pointers)?.BindToHandler(None, &BHID_DataObject)?
    };
    let receipts = unsafe { SHCreateDataObject(None, None, None)? };
    let [Some(performed), Some(logical), Some(pasted)] = [
        CFSTR_PERFORMEDDROPEFFECT,
        CFSTR_LOGICALPERFORMEDDROPEFFECT,
        CFSTR_PASTESUCCEEDED,
    ]
    .map(data::clipboard_format) else {
        return Err("无法注册 Shell 回执格式".into());
    };
    // Do not set CFSTR_PREFERREDDROPEFFECT. The target chooses the native
    // volume-based default and honours Ctrl, Shift and shortcut intent.
    Ok((
        ReceiptGuard {
            inner,
            receipts,
            formats: [performed, logical, pasted],
        }
        .into(),
        allowed,
    ))
}

#[derive(Clone, Copy)]
struct ActiveSource {
    token: *const c_void,
    data_identity: *mut c_void,
}

thread_local! {
    static ACTIVE_SOURCE: Cell<Option<ActiveSource>> = const { Cell::new(None) };
}

struct Active;

impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE_SOURCE.set(None);
    }
}

pub(super) fn is_local(lease: &Lease, data: &IDataObject) -> bool {
    ACTIVE_SOURCE.get().is_some_and(|active| {
        active.token == lease.cookie().0
            && data
                .cast::<IUnknown>()
                .is_ok_and(|identity| identity.as_raw() == active.data_identity)
    })
}

/// Run the native drag loop. Call with no window/model borrow or mouse capture.
/// The registration lease invalidates even while the loop dispatches messages.
pub(crate) fn start_drag(lease: &Lease, items: &[IShellItem]) -> Result<DROPEFFECT> {
    if !lease.valid() || ACTIVE_SOURCE.get().is_some() {
        return Ok(DROPEFFECT_NONE);
    }
    let (data, allowed) = payload(items)?;
    if !lease.valid() || ACTIVE_SOURCE.get().is_some() {
        return Ok(DROPEFFECT_NONE);
    }
    let identity = data.cast::<IUnknown>()?;
    ACTIVE_SOURCE.set(Some(ActiveSource {
        token: lease.cookie().0,
        data_identity: identity.as_raw(),
    }));
    let _active = Active;
    let source: IDropSource = Source(lease.clone()).into();
    let mut immediate = DROPEFFECT_NONE;
    let status = unsafe { DoDragDrop(&data, &source, allowed, &mut immediate) };
    status.ok()?;
    if status != DRAGDROP_S_DROP {
        return Ok(DROPEFFECT_NONE);
    }
    Ok(data::effect(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT)
        .or_else(|| data::effect(&data, CFSTR_PERFORMEDDROPEFFECT))
        .unwrap_or(immediate)
        & allowed)
}

#[implement(IDropSource)]
struct Source(Lease);

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() || !self.0.valid() {
            DRAGDROP_S_CANCEL
        } else if keys.contains(MK_LBUTTON) {
            S_OK
        } else {
            DRAGDROP_S_DROP
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[implement(IDataObject)]
struct ReceiptGuard {
    inner: IDataObject,
    receipts: IDataObject,
    formats: [u16; 3],
}

impl ReceiptGuard {
    // Only called with the FORMATETC pointer from the COM method's caller.
    fn route(&self, format: *const FORMATETC) -> windows::core::Result<&IDataObject> {
        let format = unsafe { format.as_ref() }.ok_or(E_POINTER)?;
        Ok(if self.formats.contains(&format.cfFormat) {
            &self.receipts
        } else {
            &self.inner
        })
    }
}

impl IDataObject_Impl for ReceiptGuard_Impl {
    fn GetData(&self, format: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        unsafe { self.route(format)?.GetData(format) }
    }

    fn GetDataHere(
        &self,
        format: *const FORMATETC,
        medium: *mut STGMEDIUM,
    ) -> windows::core::Result<()> {
        unsafe { self.route(format)?.GetDataHere(format, medium) }
    }

    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        match self.route(format) {
            Ok(data) => unsafe { data.QueryGetData(format) },
            Err(error) => error.code(),
        }
    }

    fn GetCanonicalFormatEtc(&self, input: *const FORMATETC, output: *mut FORMATETC) -> HRESULT {
        match self.route(input) {
            Ok(data) => unsafe { data.GetCanonicalFormatEtc(input, output) },
            Err(error) => error.code(),
        }
    }

    fn SetData(
        &self,
        format: *const FORMATETC,
        medium: *const STGMEDIUM,
        release: BOOL,
    ) -> windows::core::Result<()> {
        unsafe {
            self.route(format)?
                .SetData(format, medium, release.as_bool())
        }
    }

    fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<IEnumFORMATETC> {
        unsafe { self.inner.EnumFormatEtc(direction) }
    }

    fn DAdvise(
        &self,
        format: *const FORMATETC,
        flags: u32,
        sink: Ref<IAdviseSink>,
    ) -> windows::core::Result<u32> {
        unsafe { self.route(format)?.DAdvise(format, flags, sink.as_ref()) }
    }

    fn DUnadvise(&self, connection: u32) -> windows::core::Result<()> {
        unsafe { self.inner.DUnadvise(connection) }
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        unsafe { self.inner.EnumDAdvise() }
    }
}
