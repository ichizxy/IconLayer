//! An untrusted delayed renderer must never be materialized for private drags.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use windows::{
    Win32::{Foundation::E_NOTIMPL, System::Com::*},
    core::{BOOL, HRESULT, Ref, Result, implement},
};
#[implement(IDataObject)]
struct Opaque {
    formats: IDataObject,
    reads: Arc<AtomicUsize>,
}
pub(super) fn create(formats: IDataObject) -> (IDataObject, Arc<AtomicUsize>) {
    let reads = Arc::new(AtomicUsize::new(0));
    (
        Opaque {
            formats,
            reads: reads.clone(),
        }
        .into(),
        reads,
    )
}
impl IDataObject_Impl for Opaque_Impl {
    fn GetData(&self, _: *const FORMATETC) -> Result<STGMEDIUM> {
        self.reads.fetch_add(1, Ordering::AcqRel);
        Err(E_NOTIMPL.into())
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        self.reads.fetch_add(1, Ordering::AcqRel);
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        unsafe { self.formats.QueryGetData(format) }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumFormatEtc(&self, _: u32) -> Result<IEnumFORMATETC> {
        Err(E_NOTIMPL.into())
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(E_NOTIMPL.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(E_NOTIMPL.into())
    }
}
