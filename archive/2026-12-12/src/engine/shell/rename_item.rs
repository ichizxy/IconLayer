//! The Shell's `rename` verb asks its hosting view to edit a label. Our
//! surface is not an IShellView: collect the name here, then let the item's
//! real parent namespace validate and commit that name.
use super::{Pidl, Result, ShellText};
use std::{os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Win32::{
        Foundation::HWND,
        System::SystemServices::{SFGAO_CANRENAME, SFGAO_FILESYSTEM, SFGAO_FOLDER},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

#[path = "inline_label.rs"]
mod inline_label;
pub(crate) use inline_label::LabelAnchor;

pub(crate) fn can_rename(item: &IShellItem) -> bool {
    unsafe { item.GetAttributes(SFGAO_CANRENAME) }
        .is_ok_and(|attrs| attrs.contains(SFGAO_CANRENAME))
}

pub(crate) struct Rename {
    pub path: PathBuf,
    pub name: String,
    pub item: IShellItem,
}

impl Rename {
    pub(crate) fn desktop_pidl(&self) -> Option<Pidl> {
        // The result might expose an absolute path through a physical
        // parent. Never pass that to Desktop as a direct child PIDL.
        unsafe {
            let id = Pidl(SHGetIDListFromObject(&self.item).ok()?);
            (!id.0.is_null() && ILFindLastID(id.0) == id.0).then_some(id)
        }
    }
}

pub(crate) fn rename(
    owner: HWND,
    item: &IShellItem,
    anchor: LabelAnchor,
) -> Result<Option<Rename>> {
    if !can_rename(item) {
        return Err("Windows Shell 不允许重命名此项目".into());
    }
    let original = editing_name(item)?;
    let flags = unsafe { item.GetAttributes(SFGAO_FILESYSTEM | SFGAO_FOLDER)? };
    let extension = if flags.contains(SFGAO_FILESYSTEM) && !flags.contains(SFGAO_FOLDER) {
        let path = ShellText(unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? });
        let path = PathBuf::from(std::ffi::OsString::from_wide(unsafe { path.0.as_wide() }));
        use std::os::windows::ffi::OsStrExt;
        path.file_name()
            .filter(|actual| actual.encode_wide().eq(original.iter().copied()))
            .and_then(|_| path.extension())
            .filter(|ext| !ext.is_empty())
            .map(|ext| ext.encode_wide().collect::<Vec<_>>())
    } else {
        None
    };
    let mut name = original.clone();
    while let Some(edited) = inline_label::edit(
        owner,
        &anchor,
        &name,
        select_stem(&name, extension.as_deref()),
    )? {
        if edited == original {
            return Ok(None);
        }
        match set_name(owner, item, &edited) {
            Ok((folder, id)) => {
                if id.0.is_null() {
                    return Err("Windows Shell 未返回重命名后的项目；请刷新桌面".into());
                }
                let renamed = unsafe { SHCreateItemWithParent(None, &folder, id.0)? };
                return renamed_entry(&renamed).map(Some);
            }
            Err(error) if super::operation_cancelled(&*error) => return Ok(None),
            Err(error) => {
                let message: Vec<_> = format!("无法重命名：{error}")
                    .encode_utf16()
                    .chain(Some(0))
                    .collect();
                unsafe {
                    MessageBoxW(
                        Some(owner),
                        PCWSTR(message.as_ptr()),
                        w!("重命名"),
                        MB_OK | MB_ICONERROR,
                    )
                };
                name = edited;
            }
        }
    }
    Ok(None)
}

fn renamed_entry(item: &IShellItem) -> Result<Rename> {
    unsafe {
        let file = item
            .GetAttributes(SFGAO_FILESYSTEM)?
            .contains(SFGAO_FILESYSTEM);
        let identity = ShellText(item.GetDisplayName(if file {
            SIGDN_FILESYSPATH
        } else {
            SIGDN_DESKTOPABSOLUTEPARSING
        })?);
        let name = ShellText(item.GetDisplayName(SIGDN_NORMALDISPLAY)?);
        Ok(Rename {
            path: PathBuf::from(std::ffi::OsString::from_wide(identity.0.as_wide())),
            name: name.0.to_string()?,
            item: item.clone(),
        })
    }
}

fn editing_name(item: &IShellItem) -> Result<Vec<u16>> {
    let label = ShellText(unsafe { item.GetDisplayName(SIGDN_PARENTRELATIVEEDITING)? });
    Ok(unsafe { label.0.as_wide() }.to_vec())
}

fn set_name(owner: HWND, item: &IShellItem, name: &[u16]) -> Result<(IShellFolder, Pidl)> {
    const INVALID: &[u16] = &[b'/' as u16, b'\\' as u16, b':' as u16, 0];
    if name.is_empty()
        || name == [46]
        || name == [46, 46]
        || name.iter().any(|u| INVALID.contains(u))
    {
        return Err("请输入名称，而不是路径".into());
    }
    let mut replacement = Pidl(std::ptr::null_mut());
    let absolute = Pidl(unsafe { SHGetIDListFromObject(item)? });
    let mut child = std::ptr::null_mut();
    let folder: IShellFolder = unsafe { SHBindToParent(absolute.0, Some(&mut child))? };
    let label: Vec<_> = name.iter().copied().chain(Some(0)).collect();
    unsafe {
        folder.SetNameOf(
            Some(owner),
            child,
            PCWSTR(label.as_ptr()),
            SHGDNF(SHGDN_INFOLDER.0 | SHGDN_FOREDITING.0),
            Some(&mut replacement.0),
        )?;
        Ok((folder, replacement))
    }
}

fn select_stem(label: &[u16], extension: Option<&[u16]>) -> usize {
    extension
        .and_then(|ext| label.strip_suffix(ext))
        .and_then(|prefix| prefix.strip_suffix(&[46]))
        .filter(|stem| !stem.is_empty())
        .map_or(label.len(), |stem| stem.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    #[test]
    fn rename_is_scoped_to_the_shell_child_and_preserves_contents() {
        unsafe { OleInitialize(None).unwrap() };
        let root = crate::fixture::Fixture::standalone().unwrap().root;
        let old = root.join("03 备忘.txt");
        let target = root.join("03 新名字.txt");
        let bytes = std::fs::read(&old).unwrap();
        let item = super::super::item(&old).unwrap();
        let old_name = String::from_utf16(&editing_name(&item).unwrap()).unwrap();
        assert!(old_name.starts_with("03 备忘"), "{old_name}");
        let new_name: Vec<_> = old_name.replace("备忘", "新名字").encode_utf16().collect();
        assert!(
            set_name(
                HWND::default(),
                &item,
                &"../不许".encode_utf16().collect::<Vec<_>>()
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&old).unwrap(), bytes);
        let (parent, pidl) = set_name(HWND::default(), &item, &new_name).unwrap();
        assert!(!pidl.0.is_null());
        let renamed = unsafe { SHCreateItemWithParent(None, &parent, pidl.0).unwrap() };
        assert_eq!(renamed_entry(&renamed).unwrap().path, target);
        assert!(!old.exists());
        assert_eq!(std::fs::read(&target).unwrap(), bytes);
        drop(item);
        drop(renamed);
        unsafe { OleUninitialize() };
    }
}
