//! Shell ID lists preserve virtual items and mixed selections without inventing paths.
use super::data::{MAX_BYTES, MAX_PATHS, Medium, file_data, read_paths, supports_paths};
use crate::domain::catalog::ItemTarget;
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    ptr::null_mut,
};
use windows::{
    Win32::{
        Foundation::S_OK,
        System::{
            Com::*, DataExchange::RegisterClipboardFormatW, Memory::*,
            SystemServices::SFGAO_FILESYSTEM,
        },
        UI::Shell::{Common::ITEMIDLIST, *},
    },
    core::{PCWSTR, PWSTR},
};
mod checks;

pub(super) struct Pidl(pub(super) *mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(Some(self.0.cast()));
        }
    }
}
struct Text(PWSTR);
impl Drop for Text {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(Some(self.0.0.cast()));
        }
    }
}
fn format() -> Result<FORMATETC, String> {
    let id = unsafe { RegisterClipboardFormatW(CFSTR_SHELLIDLIST) };
    if id == 0 {
        return Err("无法注册 Shell 项目格式".into());
    }
    Ok(FORMATETC {
        cfFormat: id as u16,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    })
}
fn supports_id_list(data: &IDataObject) -> bool {
    format().is_ok_and(|format| unsafe { data.QueryGetData(&format) == S_OK })
}
pub(in crate::platform::windows) fn supports_items(data: &IDataObject) -> bool {
    supports_id_list(data) || supports_paths(data)
}
pub(super) fn parse_target(target: &ItemTarget) -> Result<Pidl, String> {
    let name: Vec<u16> = match target {
        ItemTarget::FileSystem(path) if path.is_absolute() => {
            let path: PathBuf = path.components().collect();
            path.as_os_str().encode_wide().collect()
        }
        ItemTarget::Shell(id) if id.starts_with("::{") && id.len() <= 32768 => {
            id.encode_utf16().collect()
        }
        _ => return Err("拖放项目标识无效".into()),
    };
    if name.contains(&0) {
        return Err("项目标识含空字符".into());
    }
    let mut name = name;
    name.push(0);
    let mut pidl = Pidl(null_mut());
    unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut pidl.0, 0, None) }
        .map_err(|e| e.to_string())?;
    if pidl.0.is_null() {
        return Err("无法解析拖放项目".into());
    }
    Ok(pidl)
}

/// Native Shell allocation remains alive while copying the opaque PIDL bytes.
fn pidl_bytes(pidl: &Pidl) -> Result<&[u8], String> {
    let size = unsafe { ILGetSize(Some(pidl.0)) } as usize;
    if !(2..=65536).contains(&size) {
        return Err("Shell 项目标识大小无效".into());
    }
    Ok(unsafe { std::slice::from_raw_parts(pidl.0.cast(), size) })
}
fn attach(data: &IDataObject, format: &FORMATETC, bytes: &[u8]) -> Result<(), String> {
    unsafe {
        let memory =
            GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()).map_err(|e| e.to_string())?;
        let mut medium = Medium(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        });
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return Err("无法写入 Shell 拖放数据".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast(), bytes.len());
        let _ = GlobalUnlock(memory);
        data.SetData(format, &medium.0, true)
            .map_err(|e| e.to_string())?;
        medium.0 = STGMEDIUM::default(); // Object consumed the medium on success.
    }
    Ok(())
}

pub(in crate::platform::windows) fn item_data(
    targets: &[ItemTarget],
) -> Result<IDataObject, String> {
    if targets.is_empty() || targets.len() > MAX_PATHS {
        return Err("拖放需要 1–8192 个项目".into());
    }
    if let Some(paths) = targets
        .iter()
        .map(|t| t.file_path().map(ToOwned::to_owned))
        .collect::<Option<Vec<_>>>()
    {
        return file_data(&paths);
    }
    // CIDA's empty parent means Desktop; children can then be absolute PIDLs,
    // preserving files from multiple parents and virtual desktop objects together.
    let mut bytes = vec![0u8; 4 + (targets.len() + 1) * 4];
    bytes[..4].copy_from_slice(&(targets.len() as u32).to_le_bytes());
    let offset = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&offset.to_le_bytes());
    bytes.extend([0, 0]);
    for (index, target) in targets.iter().enumerate() {
        // Release each native allocation before parsing the next selected item.
        let pidl = parse_target(target)?;
        let child = pidl_bytes(&pidl)?;
        if bytes.len() + child.len() > MAX_BYTES {
            return Err("Shell 拖放数据过大".into());
        }
        let offset = bytes.len() as u32;
        bytes[8 + index * 4..12 + index * 4].copy_from_slice(&offset.to_le_bytes());
        bytes.extend(child);
    }
    unsafe {
        // A generic Shell container, populated with the complete standard format.
        // Do not supply multi-segment absolute PIDLs as one-child apidl arguments.
        let data: IDataObject = SHCreateDataObject(None, None, None).map_err(|e| e.to_string())?;
        attach(&data, &format()?, &bytes)?;
        Ok(data)
    }
}

pub(in crate::platform::windows) fn read_items(
    data: &IDataObject,
) -> Result<Vec<ItemTarget>, String> {
    if !supports_id_list(data) {
        return read_paths(data)
            .map(|paths| paths.into_iter().map(ItemTarget::FileSystem).collect());
    }
    // Prefer the complete ID list over CF_HDROP: mixed sources may offer a partial
    // file-only representation. A broken ID list must not silently drop members.
    let bytes = unsafe {
        let medium = Medium(data.GetData(&format()?).map_err(|e| e.to_string())?);
        if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
            return Err("Shell 拖放存储类型无效".into());
        }
        let memory = medium.0.u.hGlobal;
        let length = GlobalSize(memory);
        if !(12..=MAX_BYTES).contains(&length) {
            return Err("Shell 拖放数据大小无效".into());
        }
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return Err("无法读取 Shell 拖放数据".into());
        }
        let bytes = std::slice::from_raw_parts(pointer.cast::<u8>(), length).to_vec();
        let _ = GlobalUnlock(memory);
        bytes
    };
    let pidls = parse_cida(&bytes)?;
    let mut targets = Vec::with_capacity(pidls.len() - 1);
    let mut decoded_bytes = 0usize;
    for child in &pidls[1..] {
        // All lengths and terminators are checked before passing a PIDL to Shell.
        let absolute =
            Pidl(unsafe { ILCombine(Some(pidls[0].as_ptr().cast()), Some(child.as_ptr().cast())) });
        if absolute.0.is_null() {
            return Err("无法组合 Shell 项目标识".into());
        }
        let item: IShellItem =
            unsafe { SHCreateItemFromIDList(absolute.0) }.map_err(|e| e.to_string())?;
        let filesystem = unsafe { item.GetAttributes(SFGAO_FILESYSTEM) }
            .map_err(|e| e.to_string())?
            .contains(SFGAO_FILESYSTEM);
        let name = Text(
            unsafe {
                item.GetDisplayName(if filesystem {
                    SIGDN_FILESYSPATH
                } else {
                    SIGDN_DESKTOPABSOLUTEPARSING
                })
            }
            .map_err(|e| e.to_string())?,
        );
        let target = if filesystem {
            let path = PathBuf::from(OsString::from_wide(unsafe { name.0.as_wide() }));
            if !path.is_absolute() {
                return Err("Shell 返回了相对文件路径".into());
            }
            ItemTarget::FileSystem(path)
        } else {
            let id = unsafe { name.0.to_string() }.map_err(|e| e.to_string())?;
            if !id.starts_with("::{") || id.len() > 32768 {
                return Err("暂不支持此系统项目标识".into());
            }
            ItemTarget::Shell(id)
        };
        // A shared long parent may expand many small relative children. Bound
        // the decoded output as well as the serialized input.
        let length = match &target {
            ItemTarget::FileSystem(path) => {
                path.as_os_str().encode_wide().count().saturating_mul(2)
            }
            ItemTarget::Shell(id) => id.len(),
        };
        decoded_bytes = decoded_bytes.saturating_add(length);
        if decoded_bytes > MAX_BYTES {
            return Err("解析后的 Shell 拖放列表过大".into());
        }
        targets.push(target);
    }
    Ok(targets)
}

/// Bound every PIDL by the next offset before walking it, so overlaps cannot
/// cause repeated scans or let one list consume a sibling's bytes.
fn parse_cida(bytes: &[u8]) -> Result<Vec<&[u8]>, String> {
    if bytes.len() < 12 || bytes.len() > MAX_BYTES {
        return Err("Shell 列表头大小无效".into());
    }
    let count = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    if !(1..=MAX_PATHS).contains(&count) {
        return Err("Shell 项目数量无效".into());
    }
    let header = 4 + (count + 1) * 4;
    if header > bytes.len() {
        return Err("Shell 列表偏移表不完整".into());
    }
    let mut offsets = Vec::with_capacity(count + 1);
    for index in 0..=count {
        let at = 4 + index * 4;
        let offset = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        if offset < header || offset > bytes.len() - 2 {
            return Err("Shell 列表偏移越界".into());
        }
        offsets.push((offset, index));
    }
    offsets.sort_unstable();
    let mut output = vec![&[][..]; count + 1];
    for (position, &(start, index)) in offsets.iter().enumerate() {
        let limit = offsets.get(position + 1).map_or(bytes.len(), |v| v.0);
        let mut end = start;
        loop {
            if end + 2 > limit || end + 2 - start > 65536 {
                return Err("Shell 项目标识未终止或重叠".into());
            }
            let size = u16::from_le_bytes(bytes[end..end + 2].try_into().unwrap()) as usize;
            if size == 0 {
                if index != 0 && end == start {
                    return Err("Shell 子项目为空".into());
                }
                output[index] = &bytes[start..end + 2];
                break;
            }
            if size < 2 {
                return Err("Shell 项目长度无效".into());
            }
            end += size;
        }
    }
    Ok(output)
}
