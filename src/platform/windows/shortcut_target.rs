//! Read-only .lnk inspection on the catalog worker. No Resolve/Save, target
//! activation, MSI, search, network probe or content hydration is requested.
use crate::domain::shortcut::ShortcutStatus;
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
};
use windows::{
    Win32::{System::Com::*, UI::Shell::*},
    core::{Interface, PCWSTR},
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{Environment::ExpandEnvironmentStringsW, WindowsProgramming::DRIVE_FIXED},
};

pub(super) struct Inspector {
    _apartment: super::ole::Apartment,
}
impl Inspector {
    pub fn new() -> windows::core::Result<Self> {
        Ok(Self {
            _apartment: super::ole::Apartment::new()?,
        })
    }
    pub fn inspect(&self, path: &Path, size: Option<u64>) -> ShortcutStatus {
        if size.is_none_or(|size| size > 1024 * 1024) {
            return ShortcutStatus::Unverified("快捷方式大小未知或超过 1 MiB".into());
        }
        let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let attrs = unsafe { GetFileAttributesW(name.as_ptr()) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            return ShortcutStatus::Unreadable(std::io::Error::last_os_error().to_string());
        }
        if attrs & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE) != 0 {
            return ShortcutStatus::Unverified("快捷方式本身是重解析或脱机项目".into());
        }
        match unsafe { self.read(&name) } {
            Ok(raw) if raw.is_empty() => {
                ShortcutStatus::Unverified("系统、应用或无文件路径目标".into())
            }
            Ok(raw) => local_target(&raw),
            Err(error) => ShortcutStatus::Unreadable(error.to_string()),
        }
    }
    unsafe fn read(&self, name: &[u16]) -> windows::core::Result<Vec<u16>> {
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let file: IPersistFile = link.cast()?;
            file.Load(PCWSTR(name.as_ptr()), STGM_READ)?;
            let mut raw = vec![0; 32768];
            link.GetPath(&mut raw, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            raw.truncate(raw.iter().position(|v| *v == 0).unwrap_or(raw.len()));
            Ok(raw)
        }
    }
}
fn local_target(raw: &[u16]) -> ShortcutStatus {
    // GetPath is documented with a MAX_PATH return limit. A full buffer could
    // be truncated; never conclude that such a target is missing.
    if raw.len() >= 259 {
        return ShortcutStatus::Unverified("目标路径超过可靠读取范围".into());
    }
    let mut input = raw.to_vec();
    input.push(0);
    let mut expanded = vec![0u16; 32768];
    let length = unsafe {
        ExpandEnvironmentStringsW(input.as_ptr(), expanded.as_mut_ptr(), expanded.len() as u32)
    } as usize;
    if length == 0 || length > expanded.len() {
        return ShortcutStatus::Unverified("目标环境变量无法展开".into());
    }
    expanded.truncate(length - 1);
    if expanded.contains(&(b'%' as u16)) {
        return ShortcutStatus::Unverified("目标包含未展开的环境变量".into());
    }
    let path = PathBuf::from(OsString::from_wide(&expanded));
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return ShortcutStatus::Unverified("相对目标路径".into());
    };
    if !matches!(prefix.kind(), Prefix::Disk(_)) || parts.next() != Some(Component::RootDir) {
        return ShortcutStatus::Unverified("网络、设备或非本地绝对目标".into());
    }
    let mut drive_name = prefix.as_os_str().to_os_string();
    drive_name.push("\\");
    let drive = PathBuf::from(drive_name);
    let drive_name: Vec<_> = drive.as_os_str().encode_wide().chain(Some(0)).collect();
    if unsafe { GetDriveTypeW(drive_name.as_ptr()) } != DRIVE_FIXED {
        return ShortcutStatus::Unverified("目标不在可校验的本地固定卷".into());
    }
    let mut normalized = drive;
    for part in parts {
        match part {
            Component::Normal(p) => normalized.push(p),
            Component::ParentDir => {
                if !normalized.pop() {
                    return ShortcutStatus::Unverified("目标路径越过卷根".into());
                }
            }
            Component::CurDir => {}
            _ => return ShortcutStatus::Unverified("目标路径格式无效".into()),
        }
    }
    let mut prefix_path = PathBuf::new();
    for part in normalized.components() {
        prefix_path.push(part);
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        let name: Vec<_> = prefix_path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let attrs = unsafe { GetFileAttributesW(name.as_ptr()) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            let error = std::io::Error::last_os_error();
            // A disappearing/unmounted volume is not proof that the saved
            // target was deleted, even if its root reports PATH_NOT_FOUND.
            if matches!(part, Component::RootDir) {
                return ShortcutStatus::Inaccessible {
                    target: normalized,
                    reason: error.to_string(),
                };
            }
            return target_error(normalized, error);
        }
        if attrs & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE) != 0 {
            return ShortcutStatus::Unverified("目标经过重解析或脱机项目，未跟随".into());
        }
    }
    ShortcutStatus::Available(normalized)
}
fn target_error(target: PathBuf, error: std::io::Error) -> ShortcutStatus {
    match error.raw_os_error().map(|v| v as u32) {
        Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => ShortcutStatus::Missing(target),
        _ => ShortcutStatus::Inaccessible {
            target,
            reason: error.to_string(),
        },
    }
}
#[cfg(test)]
mod checks {
    use super::*;
    #[test]
    fn only_definite_not_found_errors_are_missing_and_unknown_targets_are_not_probed() {
        let target = std::env::current_dir()
            .unwrap()
            .join("test/output/unknown-target");
        for error in [
            ERROR_ACCESS_DENIED,
            ERROR_NOT_READY,
            ERROR_BAD_NETPATH,
            ERROR_SHARING_VIOLATION,
            ERROR_INVALID_NAME,
        ] {
            assert!(matches!(
                target_error(
                    target.clone(),
                    std::io::Error::from_raw_os_error(error as i32)
                ),
                ShortcutStatus::Inaccessible { .. }
            ));
        }
        for error in [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND] {
            assert_eq!(
                target_error(
                    target.clone(),
                    std::io::Error::from_raw_os_error(error as i32)
                ),
                ShortcutStatus::Missing(target.clone())
            );
        }
        for value in [
            r"\\unreachable.invalid\share\file",
            r"\\?\C:\long",
            "relative.txt",
            "%DESKTOP_ORGANIZER_UNSET_TEST_VARIABLE%\\file",
            &"x".repeat(260),
        ] {
            assert!(matches!(
                local_target(&value.encode_utf16().collect::<Vec<_>>()),
                ShortcutStatus::Unverified(_)
            ));
        }
    }
}
