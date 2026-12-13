//! Read actual Shell identities, not the display text or an inferred Desktop path.
use super::{Result, resolve};
use crate::desktop::{Pidl, ShellText};
use std::{collections::BTreeSet, ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Win32::{
        Foundation::{HGLOBAL, S_OK},
        System::{
            Com::*,
            DataExchange::RegisterClipboardFormatW,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_HDROP, DROPEFFECT, ReleaseStgMedium},
            SystemServices::SFGAO_FILESYSTEM,
        },
        UI::Shell::*,
    },
    core::PCWSTR,
};

const MAX_ITEMS: usize = 8192;
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_PIDL: usize = 65536;

pub(crate) struct ShellItem {
    pub item: IShellItem,
    /// Filesystem path or the Shell's absolute namespace parsing name.
    pub path: PathBuf,
    pub filesystem: bool,
}

impl ShellItem {
    pub(super) fn new(item: IShellItem) -> Result<Self> {
        let filesystem =
            unsafe { item.GetAttributes(SFGAO_FILESYSTEM)? }.contains(SFGAO_FILESYSTEM);
        let kind = if filesystem {
            SIGDN_FILESYSPATH
        } else {
            SIGDN_DESKTOPABSOLUTEPARSING
        };
        let name = ShellText(unsafe { item.GetDisplayName(kind)? });
        if name.0.is_null() {
            return Err("Shell 未返回项目名称".into());
        }
        let path = PathBuf::from(OsString::from_wide(unsafe { name.0.as_wide() }));
        if path.as_os_str().is_empty() || (filesystem && !path.is_absolute()) {
            return Err("Shell 返回了无效项目名称".into());
        }
        Ok(Self {
            item,
            path,
            filesystem,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ItemFormat {
    IdList(u16),
    Paths,
    None,
}

impl ItemFormat {
    pub fn query(data: &IDataObject) -> Self {
        // ID lists preserve namespace items and mixed selections. If a source
        // advertises a complete list, don't silently accept a file-only subset.
        if let Some(id) = clipboard_format(CFSTR_SHELLIDLIST)
            && unsafe { data.QueryGetData(&global_format(id)) } == S_OK
        {
            Self::IdList(id)
        } else if unsafe { data.QueryGetData(&global_format(CF_HDROP.0)) } == S_OK {
            Self::Paths
        } else {
            Self::None
        }
    }

    pub fn read(self, data: &IDataObject) -> Result<Vec<ShellItem>> {
        let items = match self {
            Self::IdList(id) => read_id_list(data, id)?,
            Self::Paths => read_paths(data)?,
            Self::None => return Err("格式不含 Shell 项目".into()),
        };
        // Keep Shell order. A repeated exact locator is one logical item.
        let mut seen = BTreeSet::new();
        let mut units = 0usize;
        let mut result = Vec::with_capacity(items.len());
        for item in items {
            let item = ShellItem::new(item)?;
            // A small ID list may expand its common parent for every item.
            units += item.path.as_os_str().len();
            if units > MAX_BYTES {
                return Err("Shell 项目名称列表过大".into());
            }
            if seen.insert((item.filesystem, item.path.clone())) {
                result.push(item);
            }
        }
        Ok(result)
    }
}

pub(super) fn clipboard_format(key: PCWSTR) -> Option<u16> {
    let id = unsafe { RegisterClipboardFormatW(key) } as u16;
    (id != 0).then_some(id)
}

fn global_format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

struct Medium(STGMEDIUM);

impl Drop for Medium {
    fn drop(&mut self) {
        unsafe { ReleaseStgMedium(&mut self.0) };
    }
}

struct GlobalLockGuard(HGLOBAL);

impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalUnlock(self.0);
        }
    }
}

fn read_global<T>(
    data: &IDataObject,
    id: u16,
    read: impl FnOnce(&[u8], HGLOBAL) -> Result<T>,
) -> Result<T> {
    let medium = Medium(unsafe { data.GetData(&global_format(id))? });
    if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return Err("Shell 拖放存储类型无效".into());
    }
    let memory = unsafe { medium.0.u.hGlobal };
    let size = unsafe { GlobalSize(memory) };
    if !(1..=MAX_BYTES).contains(&size) {
        return Err("Shell 拖放数据大小无效".into());
    }
    let locked = unsafe { GlobalLock(memory) };
    if locked.is_null() {
        return Err("无法读取 Shell 拖放数据".into());
    }
    let _unlock = GlobalLockGuard(memory);
    read(
        unsafe { std::slice::from_raw_parts(locked.cast(), size) },
        memory,
    )
}

pub(super) fn effect(data: &IDataObject, key: PCWSTR) -> Option<DROPEFFECT> {
    raw_effect(data, key).filter(|effect| *effect != DROPEFFECT(0))
}

pub(super) fn raw_effect(data: &IDataObject, key: PCWSTR) -> Option<DROPEFFECT> {
    read_global(data, clipboard_format(key)?, |bytes, _| {
        Ok(DROPEFFECT(word(bytes, 0).ok_or("Shell 效果回执不完整")?))
    })
    .ok()
}

fn read_id_list(data: &IDataObject, id: u16) -> Result<Vec<IShellItem>> {
    let bytes = read_global(data, id, |bytes, _| Ok(bytes.to_vec()))?;
    let pidls = cida(&bytes)?;
    pidls[1..]
        .iter()
        .map(|child| {
            // CIDA is a checked parent ID list and relative child ID lists. Their
            // allocations stay live through ILCombine and the resulting Shell item.
            let absolute = Pidl(unsafe {
                ILCombine(Some(pidls[0].as_ptr().cast()), Some(child.as_ptr().cast()))
            });
            if absolute.0.is_null() {
                return Err("无法组合 Shell 项目标识".into());
            }
            Ok(unsafe { SHCreateItemFromIDList(absolute.0)? })
        })
        .collect()
}

fn word(bytes: &[u8], index: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(index..index + 4)?.try_into().unwrap(),
    ))
}

/// Verify offset bounds, non-overlap and terminators before calling Shell.
fn cida(bytes: &[u8]) -> Result<Vec<&[u8]>> {
    let count = word(bytes, 0).ok_or("Shell 列表头不完整")? as usize;
    if !(1..=MAX_ITEMS).contains(&count) {
        return Err("Shell 项目数量无效".into());
    }
    let header = 4 + (count + 1) * 4;
    let mut offsets = Vec::with_capacity(count + 1);
    for index in 0..=count {
        let offset = word(bytes, 4 + index * 4).ok_or("Shell 列表偏移表不完整")? as usize;
        if offset < header || offset > bytes.len().saturating_sub(2) {
            return Err("Shell 列表偏移越界".into());
        }
        offsets.push((offset, index));
    }
    offsets.sort_unstable();
    let mut result = vec![&[][..]; count + 1];
    for (position, &(start, index)) in offsets.iter().enumerate() {
        let limit = offsets
            .get(position + 1)
            .map_or(bytes.len(), |entry| entry.0);
        let mut cursor = start;
        loop {
            if cursor + 2 > limit || cursor + 2 - start > MAX_PIDL {
                return Err("Shell 项目标识未终止或重叠".into());
            }
            let size = u16::from_le_bytes(bytes[cursor..cursor + 2].try_into().unwrap()) as usize;
            if size == 0 {
                if index != 0 && cursor == start {
                    return Err("Shell 子项目为空".into());
                }
                result[index] = &bytes[start..cursor + 2];
                break;
            }
            if size < 2 {
                return Err("Shell 项目标识长度无效".into());
            }
            cursor += size;
        }
    }
    Ok(result)
}

fn read_paths(data: &IDataObject) -> Result<Vec<IShellItem>> {
    let paths = read_global(data, CF_HDROP.0, |bytes, memory| {
        // DROPFILES = 20 bytes, with a byte offset and an ANSI/UTF-16
        // multi-string. Validate its bounds before passing it to DragQueryFileW.
        let offset = word(bytes, 0).ok_or("文件列表头不完整")? as usize;
        let wide = word(bytes, 16).ok_or("文件列表头不完整")? != 0;
        if offset < 20 || (wide && !offset.is_multiple_of(2)) {
            return Err("文件列表偏移无效".into());
        }
        let list = bytes.get(offset..).ok_or("文件列表偏移越界")?;
        let terminated = if wide {
            list.chunks_exact(2)
                .map(|part| part == [0, 0])
                .scan(false, |prev, zero| {
                    let end = *prev && zero;
                    *prev = zero;
                    Some(end)
                })
                .any(|end| end)
        } else {
            list.windows(2).any(|part| part == [0, 0])
        };
        if !terminated {
            return Err("文件列表未终止".into());
        }
        let drop = HDROP(memory.0);
        let count = unsafe { DragQueryFileW(drop, u32::MAX, None) } as usize;
        if !(1..=MAX_ITEMS).contains(&count) {
            return Err("文件列表项目数量无效".into());
        }
        let mut paths = Vec::with_capacity(count);
        for index in 0..count as u32 {
            let length = unsafe { DragQueryFileW(drop, index, None) } as usize;
            if !(1..=32767).contains(&length) {
                return Err("拖放文件路径长度无效".into());
            }
            let mut units = vec![0; length + 1];
            if unsafe { DragQueryFileW(drop, index, Some(&mut units)) } as usize != length {
                return Err("拖放文件路径不完整".into());
            }
            let path = PathBuf::from(OsString::from_wide(&units[..length]));
            if !path.is_absolute() {
                return Err("拖放文件路径不是绝对路径".into());
            }
            paths.push(path);
        }
        Ok(paths)
    })?;
    paths.iter().map(|path| resolve(path)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cida_rejects_overlaps_and_unterminated_pidls() {
        let mut bytes = [0u8; 22];
        for (index, word) in [1u32, 12, 14].iter().enumerate() {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        assert!(cida(&bytes).is_err(), "empty child");
        bytes[14..20].copy_from_slice(&[4, 0, 7, 7, 0, 0]);
        assert_eq!(cida(&bytes).unwrap(), [&[0, 0][..], &bytes[14..20]]);
        bytes[8] = 13;
        assert!(cida(&bytes).is_err(), "overlap");
        bytes[8] = 14;
        bytes[18] = 64;
        assert!(cida(&bytes).is_err(), "missing terminator");
    }
}
