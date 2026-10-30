use std::{
    ffi::OsString,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
};
use windows::Win32::{
    System::{Com::*, Memory::*, Ole::*},
    UI::Shell::*,
};

pub(super) const MAX_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MAX_PATHS: usize = 8192;
fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}
pub(super) struct Medium(pub STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        unsafe {
            ReleaseStgMedium(&mut self.0);
        }
    }
}
pub(super) fn effect_feedback(
    data: &IDataObject,
    name: windows::core::PCWSTR,
) -> Option<DROPEFFECT> {
    unsafe {
        let id = windows::Win32::System::DataExchange::RegisterClipboardFormatW(name);
        if id == 0 {
            return None;
        }
        let format = FORMATETC {
            cfFormat: id as u16,
            ..format()
        };
        let medium = Medium(data.GetData(&format).ok()?);
        if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
            return None;
        }
        let memory = medium.0.u.hGlobal;
        if GlobalSize(memory) < 4 {
            return None;
        }
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return None;
        }
        let value = pointer.cast::<u32>().read_unaligned();
        let _ = GlobalUnlock(memory);
        Some(DROPEFFECT(value))
    }
}
pub(super) fn set_effect(
    data: &IDataObject,
    name: windows::core::PCWSTR,
    effect: DROPEFFECT,
) -> Result<(), String> {
    unsafe {
        let id = windows::Win32::System::DataExchange::RegisterClipboardFormatW(name);
        if id == 0 {
            return Err("无法注册拖放操作格式".into());
        }
        let memory = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4).map_err(|e| e.to_string())?;
        let mut medium = Medium(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        });
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return Err(windows::core::Error::from_thread().to_string());
        }
        pointer.cast::<u32>().write_unaligned(effect.0);
        let _ = GlobalUnlock(memory);
        data.SetData(
            &FORMATETC {
                cfFormat: id as u16,
                ..format()
            },
            &medium.0,
            true,
        )
        .map_err(|e| e.to_string())?;
        medium.0 = STGMEDIUM::default();
        Ok(())
    }
}
pub(in crate::platform::windows) fn supports_paths(data: &IDataObject) -> bool {
    unsafe { data.QueryGetData(&format()) == windows::Win32::Foundation::S_OK }
}
pub(in crate::platform::windows) fn file_data(paths: &[PathBuf]) -> Result<IDataObject, String> {
    if paths.is_empty() || paths.len() > MAX_PATHS || paths.iter().any(|p| !p.is_absolute()) {
        return Err("拖放需要 1–8192 个绝对文件路径".into());
    }
    let mut names = Vec::<u16>::new();
    for path in paths {
        let normalized: PathBuf = path.components().collect();
        let name: Vec<_> = normalized.as_os_str().encode_wide().collect();
        if name.contains(&0) {
            return Err("文件路径含空字符".into());
        }
        names.extend(name);
        names.push(0);
    }
    names.push(0);
    let bytes = size_of::<DROPFILES>() + names.len() * 2;
    if bytes > MAX_BYTES {
        return Err("拖放路径数据过大".into());
    }
    unsafe {
        // Shell container supports SetData; it owns the HGLOBAL only on success.
        let data: IDataObject = SHCreateDataObject(None, None, None).map_err(|e| e.to_string())?;
        let memory =
            GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes).map_err(|e| e.to_string())?;
        let mut medium = Medium(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        });
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return Err(windows::core::Error::from_thread().to_string());
        }
        pointer.cast::<DROPFILES>().write(DROPFILES {
            pFiles: size_of::<DROPFILES>() as u32,
            fWide: true.into(),
            ..Default::default()
        });
        std::ptr::copy_nonoverlapping(
            names.as_ptr(),
            pointer.cast::<u8>().add(size_of::<DROPFILES>()).cast(),
            names.len(),
        );
        let _ = GlobalUnlock(memory);
        data.SetData(&format(), &medium.0, true)
            .map_err(|e| e.to_string())?;
        // SetData(fRelease=true) consumed the storage medium.
        medium.0 = STGMEDIUM::default();
        Ok(data)
    }
}
pub(in crate::platform::windows) fn read_paths(data: &IDataObject) -> Result<Vec<PathBuf>, String> {
    unsafe {
        let medium = Medium(data.GetData(&format()).map_err(|e| e.to_string())?);
        if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
            return Err("文件拖放数据类型无效".into());
        }
        let memory = medium.0.u.hGlobal;
        let length = GlobalSize(memory);
        if !(size_of::<DROPFILES>() + 4..=MAX_BYTES).contains(&length) {
            return Err("文件拖放数据大小无效".into());
        }
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return Err("无法读取文件拖放数据".into());
        }
        // Length is bounded before forming a slice. No pointer survives unlock.
        let result = parse(std::slice::from_raw_parts(pointer.cast::<u8>(), length));
        let _ = GlobalUnlock(memory);
        result
    }
}
fn parse(bytes: &[u8]) -> Result<Vec<PathBuf>, String> {
    if bytes.len() < size_of::<DROPFILES>() {
        return Err("缺少文件拖放头".into());
    }
    // Input is untrusted; read_unaligned and explicit bounds avoid trusting offsets.
    let header = unsafe { bytes.as_ptr().cast::<DROPFILES>().read_unaligned() };
    let offset = header.pFiles as usize;
    if !header.fWide.as_bool()
        || offset < size_of::<DROPFILES>()
        || offset >= bytes.len()
        || offset % 2 != 0
    {
        return Err("文件拖放头无效或不是 Unicode 文件列表".into());
    }
    let words: Vec<_> = bytes[offset..]
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    let mut paths = Vec::new();
    let mut start = 0;
    for (end, word) in words.iter().enumerate() {
        if *word != 0 {
            continue;
        }
        if end == start {
            return if paths.is_empty() {
                Err("文件列表为空".into())
            } else {
                Ok(paths)
            };
        }
        let path = PathBuf::from(OsString::from_wide(&words[start..end]));
        if !path.is_absolute() || paths.len() >= MAX_PATHS {
            return Err("文件路径无效或数量过多".into());
        }
        paths.push(path);
        start = end + 1;
    }
    Err("文件列表未正确终止".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_data_round_trip_preserves_unicode_and_multiple_parents() {
        let _ole = super::super::Apartment::new().unwrap();
        let paths = vec![
            PathBuf::from(r"C:\fixture\测试.txt"),
            PathBuf::from(r"D:\different\第二项.lnk"),
        ];
        for _ in 0..50 {
            let data = file_data(&paths).unwrap();
            assert!(supports_paths(&data));
            assert_eq!(read_paths(&data).unwrap(), paths);
        }
    }
    #[test]
    fn malformed_offsets_and_unterminated_paths_are_rejected() {
        assert!(parse(&[]).is_err());
        let mut bytes = vec![0; 40];
        bytes[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
        assert!(parse(&bytes).is_err());
        bytes[..4].copy_from_slice(&20u32.to_le_bytes());
        assert!(parse(&bytes).is_err());
        for word in bytes[20..].chunks_exact_mut(2) {
            word.copy_from_slice(&65u16.to_le_bytes());
        }
        assert!(parse(&bytes).is_err());
        assert!(file_data(&[PathBuf::from("relative.txt")]).is_err());
    }
}
