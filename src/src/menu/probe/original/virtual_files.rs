//! Private provider input. Register format names only; never publish the
//! object, open the clipboard or resolve a path.
use super::*;
use windows::{
    Win32::System::{
        Com::*,
        DataExchange::RegisterClipboardFormatW,
        Memory::*,
        Ole::{CF_HDROP, ReleaseStgMedium},
    },
    core::{Ref, Result},
};

#[derive(Default)]
struct Reads {
    invoking: Cell<bool>,
    prefetch: Cell<bool>,
    descriptor: Cell<u32>,
    contents: Cell<u32>,
}

#[derive(Clone)]
pub(super) struct Offer {
    object: IDataObject,
    formats: [FORMATETC; 2],
    reads: Rc<Reads>,
}

impl Offer {
    pub(super) fn new() -> Result<Self> {
        let mut formats = [FORMATETC::default(); 2];
        for (fmt, (name, index, medium)) in formats.iter_mut().zip([
            (CFSTR_FILEDESCRIPTORW, -1, TYMED_HGLOBAL),
            (CFSTR_FILECONTENTS, 0, TYMED_ISTREAM),
        ]) {
            fmt.cfFormat = unsafe { RegisterClipboardFormatW(name) } as u16;
            if fmt.cfFormat == 0 {
                return Err(E_FAIL.into());
            }
            fmt.dwAspect = DVASPECT_CONTENT.0;
            fmt.lindex = index;
            fmt.tymed = medium.0 as u32;
        }
        let reads = Rc::new(Reads::default());
        let object = Files {
            formats,
            reads: reads.clone(),
        }
        .into();
        Ok(Self {
            object,
            formats,
            reads,
        })
    }

    pub(super) fn offered(&self) -> Result<bool> {
        let ids = unsafe { RegisterClipboardFormatW(CFSTR_SHELLIDLIST) } as u16;
        for id in [CF_HDROP.0, ids] {
            let path = FORMATETC {
                cfFormat: id,
                ..self.formats[0]
            };
            if id == 0 || unsafe { self.object.QueryGetData(&path) } != DV_E_FORMATETC {
                return Err(E_FAIL.into());
            }
        }
        Ok(self
            .formats
            .iter()
            .all(|fmt| unsafe { self.object.QueryGetData(fmt) == S_OK }))
    }

    // Only the Shell fixture's InvokeCommand may start delayed rendering.
    pub(super) fn consume(&self) -> Result<()> {
        self.reads.invoking.set(true);
        let result = self.formats.iter().try_for_each(|fmt| unsafe {
            let mut medium = self.object.GetData(fmt)?;
            ReleaseStgMedium(&mut medium);
            Ok(())
        });
        self.reads.invoking.set(false);
        result
    }

    pub(super) fn check(&self, case: &str, consumed: bool) -> AppResult<()> {
        let reads = &self.reads;
        let counts = (reads.descriptor.get(), reads.contents.get());
        if reads.prefetch.get() || counts != (u32::from(consumed), u32::from(consumed)) {
            return Err(format!(
                "虚拟文件读取时机错误 {case}: prefetch={} reads={counts:?}",
                reads.prefetch.get()
            ));
        }
        Ok(())
    }
}

#[implement(IDataObject)]
struct Files {
    formats: [FORMATETC; 2],
    reads: Rc<Reads>,
}

impl IDataObject_Impl for Files_Impl {
    fn QueryGetData(&self, fmt: *const FORMATETC) -> HRESULT {
        let Some(request) = (unsafe { fmt.as_ref() }) else {
            return E_POINTER;
        };
        if self.formats.iter().any(|f| {
            f.cfFormat == request.cfFormat
                && f.dwAspect == request.dwAspect
                && f.lindex == request.lindex
                && f.tymed & request.tymed != 0
        }) {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetData(&self, fmt: *const FORMATETC) -> Result<STGMEDIUM> {
        if !self.reads.invoking.get() {
            self.reads.prefetch.set(true);
            return Err(E_ACCESSDENIED.into());
        }
        self.QueryGetData(fmt).ok()?;
        if unsafe { (*fmt).lindex } == 0 {
            self.reads.contents.set(self.reads.contents.get() + 1);
            let stream = unsafe { SHCreateMemStream(Some(b"sample")) }.ok_or(E_OUTOFMEMORY)?;
            return Ok(STGMEDIUM {
                tymed: TYMED_ISTREAM.0 as u32,
                u: STGMEDIUM_0 {
                    pstm: std::mem::ManuallyDrop::new(Some(stream)),
                },
                ..Default::default()
            });
        }
        self.reads.descriptor.set(self.reads.descriptor.get() + 1);
        let mut group = FILEGROUPDESCRIPTORW {
            cItems: 1,
            ..Default::default()
        };
        let name = HSTRING::from("远程 样本.txt");
        let mut filename = [0; 260];
        filename[..name.len()].copy_from_slice(&name);
        group.fgd[0].cFileName = filename;
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, size_of::<FILEGROUPDESCRIPTORW>())?;
            let mut medium = STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: memory },
                ..Default::default()
            };
            let buffer = GlobalLock(memory).cast::<FILEGROUPDESCRIPTORW>();
            if buffer.is_null() {
                ReleaseStgMedium(&mut medium);
                return Err(E_OUTOFMEMORY.into());
            }
            buffer.write(group);
            let _ = GlobalUnlock(memory);
            Ok(medium)
        }
    }

    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        self.reads.prefetch.set(true);
        Err(E_ACCESSDENIED.into())
    }
    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        unsafe { SHCreateStdEnumFmtEtc(&self.formats) }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}
