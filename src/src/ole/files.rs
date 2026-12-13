//! File operations belong to the selected Shell object. We verify the objects
//! before hand-off; never resolve a command, retry a Drop, or delete a source.
use super::EFFECTS;
use crate::{
    AppResult, shell,
    snapshot::{Bound, Stamp, stamp},
};
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::OsStringExt,
    path::Path,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Ole::*, SystemServices::*},
        UI::Shell::*,
    },
    core::{HSTRING, Interface},
};

#[derive(PartialEq)]
struct Entry {
    name: OsString,
    stamp: Option<Stamp>,
}

impl Entry {
    fn read(item: &IShellItem) -> AppResult<Self> {
        unsafe {
            let file = item
                .GetAttributes(SFGAO_FILESYSTEM)
                .map_err(shell::error)?
                .contains(SFGAO_FILESYSTEM);
            let format = if file {
                SIGDN_FILESYSPATH
            } else {
                SIGDN_DESKTOPABSOLUTEPARSING
            };
            let text = item.GetDisplayName(format).map_err(shell::error)?;
            let name = OsString::from_wide(text.as_wide());
            CoTaskMemFree(Some(text.0.cast()));
            let stamp = if file || Path::new(&name).is_absolute() {
                Some(stamp(&name).ok_or_else(|| format!("无法核实文件 {name:?}"))?)
            } else {
                None
            };
            Ok(Self { name, stamp })
        }
    }

    fn current(&self) -> bool {
        self.stamp.as_ref().is_none_or(|expected| {
            stamp(&self.name).is_some_and(|present| {
                present == *expected || expected.is_directory() && present.same_file(expected)
            })
        })
    }

    fn conflicts(&self, destination: &Self) -> bool {
        self.name == destination.name
            || self.stamp.as_ref().is_some_and(|source| {
                destination
                    .stamp
                    .is_some_and(|other| source.same_file(&other))
                    || source.is_directory() && Path::new(&destination.name).starts_with(&self.name)
            })
    }
}

#[derive(PartialEq)]
pub(super) struct Sources(Vec<Entry>);

impl Sources {
    /// Pin the files *before* invoking any namespace extension. A source name
    /// alone must not authorize a replacement created while Shell is pumping.
    pub fn capture(names: &[OsString]) -> AppResult<Self> {
        let mut items = Vec::with_capacity(names.len());
        for name in names {
            let stamp = stamp(name);
            if Path::new(name).is_absolute() && stamp.is_none() {
                return Err(format!("无法核实拖放源 {name:?}"));
            }
            items.push(Entry {
                name: name.clone(),
                stamp,
            });
        }
        Ok(Self(items))
    }

    pub fn read(data: &IDataObject) -> AppResult<Self> {
        // SHCreateShellItemArrayFromDataObject requires Shell IDList Array
        // on Windows 10. Ordinary applications often offer only CF_HDROP.
        // Check both representations if offered; the recipient may use either.
        let shell: Option<IShellItemArray> =
            unsafe { SHCreateShellItemArrayFromDataObject(data) }.ok();
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let paths = if unsafe { data.QueryGetData(&format) } == S_OK {
            let mut medium = unsafe { data.GetData(&format) }.map_err(shell::error)?;
            let result = hdrop(&medium);
            unsafe { ReleaseStgMedium(&mut medium) };
            Some(result?)
        } else {
            None
        };
        let Some(array) = shell else {
            return paths.ok_or("拖放源未提供文件或 Shell 项目".into());
        };
        unsafe {
            let count = array.GetCount().map_err(shell::error)?;
            if count == 0 {
                return Err("拖放源为空".into());
            }
            let mut items = Vec::new();
            for i in 0..count {
                items.push(Entry::read(&array.GetItemAt(i).map_err(shell::error)?)?);
            }
            if paths.is_some_and(|paths| paths.0 != items) {
                return Err("文件列表与 Shell 项目不一致".into());
            }
            Ok(Self(items))
        }
    }

    pub fn names(&self) -> Vec<OsString> {
        self.0.iter().map(|s| s.name.clone()).collect()
    }
    pub fn selected(&self, names: &[OsString]) -> bool {
        self.0.iter().map(|e| &e.name).eq(names)
    }

    pub fn unchanged(&self, data: &IDataObject) -> bool {
        Self::read(data).is_ok_and(|other| other == *self)
    }

    pub fn allowed(&self) -> DROPEFFECT {
        if self.0.iter().all(|s| s.stamp.is_some()) {
            EFFECTS
        } else {
            // A namespace item is not a movable file.
            DROPEFFECT_LINK
        }
    }
}

/// Only a consistent, all-filesystem selection is eligible for clipboard
/// operations. Revalidate the original file IDs after binding their parents.
pub(crate) fn clipboard_files(data: &IDataObject) -> AppResult<Vec<Bound>> {
    let entries = Sources::read(data)?.0;
    entries
        .into_iter()
        .map(|entry| {
            let name = Path::new(&entry.name);
            let parent = Bound::directory(name.parent().ok_or("无法确认源目录")?)?;
            let item = parent.child(name)?;
            if item.version != entry.stamp {
                return Err("剪贴板中的对象已改变".into());
            }
            Ok(item)
        })
        .collect()
}

fn hdrop(medium: &STGMEDIUM) -> AppResult<Sources> {
    if medium.tymed != TYMED_HGLOBAL.0 as u32 {
        return Err("CF_HDROP 存储类型不正确".into());
    }
    let drop = HDROP(unsafe { medium.u.hGlobal }.0);
    let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
    if count == 0 {
        return Err("CF_HDROP 文件列表为空".into());
    }
    let mut items = Vec::new();
    for i in 0..count {
        let len = unsafe { DragQueryFileW(drop, i, None) };
        if len == 0 || len >= 32768 {
            return Err("CF_HDROP 文件名无效".into());
        }
        let mut buf = vec![0u16; len as usize + 1];
        if unsafe { DragQueryFileW(drop, i, Some(&mut buf)) } != len {
            return Err("CF_HDROP 文件名已变更".into());
        }
        let name = OsString::from_wide(&buf[..len as usize]);
        let stamp = stamp(&name).ok_or_else(|| format!("无法核实文件 {name:?}"))?;
        items.push(Entry {
            name,
            stamp: Some(stamp),
        });
    }
    Ok(Sources(items))
}

/// Inspect a shortcut's saved target identity without Resolve, search, repair,
/// or following a command. The actual handler below is always the displayed
/// shortcut's own handler (including its arguments and working directory).
fn destination(name: &OsStr, sources: &Sources) -> AppResult<(Vec<Entry>, bool)> {
    let mut chain = Vec::new();
    unsafe {
        let mut item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(name), None).map_err(shell::error)?;
        loop {
            let entry = Entry::read(&item)?;
            if sources.0.iter().any(|source| source.conflicts(&entry)) || chain.contains(&entry) {
                return Err("不能投放到源本身、其子目录或快捷方式循环".into());
            }
            chain.push(entry);
            if !item
                .GetAttributes(SFGAO_LINK)
                .map_err(shell::error)?
                .contains(SFGAO_LINK)
            {
                // Compare the terminal Shell identity, including shortcut
                // targets. A label, path suffix or file extension proves nothing.
                let last = chain.last().unwrap();
                let bin = if last.stamp.is_none() {
                    let known: IShellItem =
                        SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)
                            .map_err(shell::error)?;
                    item.Compare(&known, SICHINT_CANONICAL.0 as u32)
                        .map_err(shell::error)?
                        == 0
                } else {
                    crate::check::isolated() && crate::check::operations::substitute(&last.name)
                };
                return Ok((chain, bin));
            }
            let link: IShellLinkW = item
                .BindToHandler(None, &BHID_SFUIObject)
                .map_err(shell::error)?;
            let id = link.GetIDList().map_err(shell::error)?;
            if id.is_null() {
                return Err("无法核实快捷方式目标".into());
            }
            let next = SHCreateItemFromIDList(id);
            CoTaskMemFree(Some(id.cast()));
            item = next.map_err(shell::error)?;
        }
    }
}

pub(super) struct Native {
    target: IDropTarget,
    chain: Vec<Entry>,
    entered: bool,
    pub(super) bin: bool,
}

impl Native {
    pub fn bind(owner: HWND, name: &OsStr, sources: &Sources) -> AppResult<Self> {
        let (chain, bin) = destination(name, sources)?;
        let target = shell::drop_target(name, owner)?;
        Ok(Self {
            target,
            chain,
            bin,
            entered: false,
        })
    }

    pub fn current(&self) -> bool {
        self.chain.iter().all(Entry::current)
    }

    pub fn hover(
        &mut self,
        data: &IDataObject,
        keys: MODIFIERKEYS_FLAGS,
        point: POINTL,
        allowed: DROPEFFECT,
    ) -> DROPEFFECT {
        let mut effect = allowed;
        let status = unsafe {
            let target = self.target.as_raw();
            let methods = self.target.vtable();
            if self.entered {
                (methods.DragOver)(target, keys, point, &mut effect)
            } else {
                let result = (methods.DragEnter)(target, data.as_raw(), keys, point, &mut effect);
                self.entered = result == S_OK;
                result
            }
        };
        if status == S_OK {
            effect & allowed
        } else {
            DROPEFFECT_NONE
        }
    }

    pub fn finish(
        &mut self,
        data: &IDataObject,
        keys: MODIFIERKEYS_FLAGS,
        point: POINTL,
        allowed: DROPEFFECT,
    ) -> DROPEFFECT {
        if self.bin {
            return DROPEFFECT_NONE;
        }
        self.entered = false;
        let mut effect = allowed;
        // Keep the actual HRESULT: DRAGDROP_S_CANCEL also passes .is_ok().
        let result = unsafe {
            (self.target.vtable().Drop)(
                self.target.as_raw(),
                data.as_raw(),
                keys,
                point,
                &mut effect,
            )
        };
        if result == S_OK {
            effect & allowed
        } else {
            DROPEFFECT_NONE
        }
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        if self.entered {
            unsafe {
                let _ = self.target.DragLeave();
            }
        }
    }
}
