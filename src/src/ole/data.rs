//! Drag results are feedback, not authorization for clipboard delete-on-paste.
//! A plain SHCreateDataObject(inner) forwards writes to the provider. Isolate
//! only the three completion formats; preserve the real selection, private
//! drag-image formats and delayed rendering of the Shell object.
use crate::{AppResult, shell, snapshot::Bound};
use std::{cell::Cell, rc::Rc};
use windows::{
    Win32::{
        Foundation::{DV_E_FORMATETC, E_POINTER},
        System::{Com::*, DataExchange::RegisterClipboardFormatW},
        UI::Shell::*,
    },
    core::{BOOL, HRESULT, Ref, Result, implement},
};

pub(super) fn outbound(selection: IDataObject) -> AppResult<IDataObject> {
    wrap(selection, None)
}

struct Lease {
    sources: Vec<Bound>,
    active: Rc<Cell<bool>>,
}

pub(crate) fn clipboard_outbound(
    selection: IDataObject,
    sources: Vec<Bound>,
    active: Rc<Cell<bool>>,
) -> AppResult<IDataObject> {
    wrap(selection, Some(Lease { sources, active }))
}

fn wrap(selection: IDataObject, lease: Option<Lease>) -> AppResult<IDataObject> {
    let completion = [
        CFSTR_PERFORMEDDROPEFFECT,
        CFSTR_LOGICALPERFORMEDDROPEFFECT,
        CFSTR_PASTESUCCEEDED,
    ]
    .map(|name| unsafe { RegisterClipboardFormatW(name) as u16 });
    if completion.contains(&0) {
        return Err("无法注册 Shell 回执格式".into());
    }
    let replies = unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)?;
    Ok(Payload {
        selection,
        replies,
        completion,
        lease,
    }
    .into())
}

#[implement(IDataObject)]
struct Payload {
    selection: IDataObject,
    replies: IDataObject,
    completion: [u16; 3],
    lease: Option<Lease>,
}

impl Payload {
    fn store(&self, format: *const FORMATETC) -> Result<&IDataObject> {
        let id = unsafe { format.as_ref() }.ok_or(E_POINTER)?.cfFormat;
        Ok(if self.completion.contains(&id) {
            &self.replies
        } else {
            if let Some(lease) = &self.lease {
                if !lease.active.get()
                    || lease.sources.is_empty()
                    || !lease.sources.iter().all(Bound::valid)
                {
                    return Err(DV_E_FORMATETC.into());
                }
                // Locator validation can pump messages and revoke this lease.
                if !lease.active.get() {
                    return Err(DV_E_FORMATETC.into());
                }
            }
            &self.selection
        })
    }
}

impl IDataObject_Impl for Payload_Impl {
    fn GetData(&self, fmt: *const FORMATETC) -> Result<STGMEDIUM> {
        unsafe {
            let mut medium = self.store(fmt)?.GetData(fmt)?;
            if let Err(e) = self.store(fmt) {
                windows::Win32::System::Ole::ReleaseStgMedium(&mut medium);
                return Err(e);
            }
            Ok(medium)
        }
    }
    fn GetDataHere(&self, fmt: *const FORMATETC, medium: *mut STGMEDIUM) -> Result<()> {
        unsafe { self.store(fmt)?.GetDataHere(fmt, medium)? };
        self.store(fmt).map(|_| ())
    }
    fn QueryGetData(&self, fmt: *const FORMATETC) -> HRESULT {
        self.store(fmt)
            .map_or_else(|e| e.code(), |store| unsafe { store.QueryGetData(fmt) })
    }
    fn GetCanonicalFormatEtc(&self, fmt: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        self.store(fmt).map_or_else(
            |e| e.code(),
            |store| unsafe { store.GetCanonicalFormatEtc(fmt, out) },
        )
    }
    fn SetData(
        &self,
        fmt: *const FORMATETC,
        medium: *const STGMEDIUM,
        release: BOOL,
    ) -> Result<()> {
        unsafe { self.store(fmt)?.SetData(fmt, medium, release.as_bool()) }
    }
    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        unsafe { self.selection.EnumFormatEtc(direction) }
    }
    fn DAdvise(&self, fmt: *const FORMATETC, flags: u32, sink: Ref<IAdviseSink>) -> Result<u32> {
        if self.lease.is_some() {
            return Err(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED.into());
        }
        unsafe { self.selection.DAdvise(fmt, flags, sink.as_ref()) }
    }
    fn DUnadvise(&self, connection: u32) -> Result<()> {
        unsafe { self.selection.DUnadvise(connection) }
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        unsafe { self.selection.EnumDAdvise() }
    }
}
