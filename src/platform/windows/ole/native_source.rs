//! Shell produces the native payload; this wrapper retains completion receipts
//! locally so a target's MOVE reply cannot trigger a second source-side deletion.
use super::items::parse_target;
use crate::domain::catalog::ItemTarget;
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, DataExchange::RegisterClipboardFormatW},
        UI::Shell::*,
    },
    core::{BOOL, HRESULT, Ref, Result, implement},
};

pub(super) fn create(targets: &[ItemTarget]) -> std::result::Result<IDataObject, String> {
    if targets.is_empty() || targets.len() > 8192 || targets.iter().any(|t| t.file_path().is_none())
    {
        return Err("原生文件拖放需要 1–8192 个文件路径".into());
    }
    let pidls = targets
        .iter()
        .map(parse_target)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let pointers: Vec<_> = pidls.iter().map(|p| p.0.cast_const()).collect();
    let inner: IDataObject = unsafe {
        SHCreateShellItemArrayFromIDLists(&pointers)
            .and_then(|items| items.BindToHandler(None, &BHID_DataObject))
    }
    .map_err(|e| e.to_string())?;
    let receipts = unsafe { SHCreateDataObject(None, None, None) }.map_err(|e| e.to_string())?;
    let formats = unsafe {
        [
            CFSTR_PERFORMEDDROPEFFECT,
            CFSTR_LOGICALPERFORMEDDROPEFFECT,
            CFSTR_PASTESUCCEEDED,
        ]
        .map(|name| RegisterClipboardFormatW(name) as u16)
    };
    if formats.contains(&0) {
        return Err("无法注册 Shell 完成回执格式".into());
    }
    Ok(Guard {
        inner,
        receipts,
        formats,
    }
    .into())
}

#[implement(IDataObject)]
struct Guard {
    inner: IDataObject,
    receipts: IDataObject,
    formats: [u16; 3],
}
impl Guard {
    fn route(&self, format: *const FORMATETC) -> Result<&IDataObject> {
        if format.is_null() {
            return Err(E_POINTER.into());
        }
        // OLE guarantees the supplied format pointer is live for this call.
        Ok(if self.formats.contains(&unsafe { (*format).cfFormat }) {
            &self.receipts
        } else {
            &self.inner
        })
    }
}
impl IDataObject_Impl for Guard_Impl {
    fn GetData(&self, format: *const FORMATETC) -> Result<STGMEDIUM> {
        unsafe { self.route(format)?.GetData(format) }
    }
    fn GetDataHere(&self, format: *const FORMATETC, medium: *mut STGMEDIUM) -> Result<()> {
        unsafe { self.route(format)?.GetDataHere(format, medium) }
    }
    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        match self.route(format) {
            Ok(data) => unsafe { data.QueryGetData(format) },
            Err(e) => e.code(),
        }
    }
    fn GetCanonicalFormatEtc(&self, input: *const FORMATETC, output: *mut FORMATETC) -> HRESULT {
        match self.route(input) {
            Ok(data) => unsafe { data.GetCanonicalFormatEtc(input, output) },
            Err(e) => e.code(),
        }
    }
    fn SetData(
        &self,
        format: *const FORMATETC,
        medium: *const STGMEDIUM,
        release: BOOL,
    ) -> Result<()> {
        unsafe {
            self.route(format)?
                .SetData(format, medium, release.as_bool())
        }
    }
    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        unsafe { self.inner.EnumFormatEtc(direction) }
    }
    fn DAdvise(&self, format: *const FORMATETC, flags: u32, sink: Ref<IAdviseSink>) -> Result<u32> {
        unsafe { self.route(format)?.DAdvise(format, flags, sink.as_ref()) }
    }
    fn DUnadvise(&self, connection: u32) -> Result<()> {
        unsafe { self.inner.DUnadvise(connection) }
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        unsafe { self.inner.EnumDAdvise() }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Apartment,
        data::{effect_feedback, set_effect},
        read_items,
    };
    use super::*;
    #[test]
    fn native_payload_roundtrips_and_move_receipts_never_delete_fixture() {
        let _ole = Apartment::new().unwrap();
        let target: ItemTarget = std::path::absolute("test/fixtures/sample-desktop/计划.txt")
            .unwrap()
            .into();
        let bytes = std::fs::read(target.file_path().unwrap()).unwrap();
        let data = create(std::slice::from_ref(&target)).unwrap();
        assert_eq!(read_items(&data).unwrap(), std::slice::from_ref(&target));
        for format in [
            CFSTR_PERFORMEDDROPEFFECT,
            CFSTR_LOGICALPERFORMEDDROPEFFECT,
            CFSTR_PASTESUCCEEDED,
        ] {
            set_effect(&data, format, windows::Win32::System::Ole::DROPEFFECT_MOVE).unwrap();
            assert_eq!(
                effect_feedback(&data, format),
                Some(windows::Win32::System::Ole::DROPEFFECT_MOVE)
            );
        }
        drop(data);
        assert_eq!(std::fs::read(target.file_path().unwrap()).unwrap(), bytes);
    }
    #[test]
    fn native_payload_preserves_sources_from_multiple_folders() {
        let _ole = Apartment::new().unwrap();
        let targets = ["test/fixtures/sample-desktop/计划.txt", "README.md"]
            .map(|p| std::path::absolute(p).unwrap().into());
        let data = create(&targets).unwrap();
        assert_eq!(read_items(&data).unwrap(), targets);
    }
}
