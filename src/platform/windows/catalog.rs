//! Read-only identity enrichment on the catalog worker, with a handle scoped to
//! each item. Reparse entries are opened as links and never hydrated/read as data.
use crate::{
    application::ports::FileCatalog, domain::catalog::*, infrastructure::catalog::FsCatalog,
};
use std::{os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};
use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;
use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*};
pub struct WindowsCatalog;
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn volume(root: &Path) -> Option<String> {
    let root = wide(root);
    let mut mount = vec![0u16; 32768];
    let mut name = [0u16; 64];
    unsafe {
        if GetVolumePathNameW(root.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) == 0
            || GetDriveTypeW(mount.as_ptr()) == DRIVE_REMOTE
            || GetVolumeNameForVolumeMountPointW(
                mount.as_ptr(),
                name.as_mut_ptr(),
                name.len() as u32,
            ) == 0
        {
            return None;
        }
    }
    let length = name.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&name[..length]).to_ascii_lowercase())
}
fn identity(path: &Path, volume: &str) -> Option<FileIdentity> {
    let path = wide(path);
    // SAFETY: metadata-only open, all share modes permit normal editing/moves;
    // buffers are exact Windows struct sizes and Handle always closes locally.
    unsafe {
        let handle = CreateFileW(
            path.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let handle = Handle(handle);
        let mut id: FILE_ID_INFO = std::mem::zeroed();
        let mut basic: FILE_BASIC_INFO = std::mem::zeroed();
        if GetFileInformationByHandleEx(
            handle.0,
            FileIdInfo,
            (&mut id as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        ) == 0
            || GetFileInformationByHandleEx(
                handle.0,
                FileBasicInfo,
                (&mut basic as *mut FILE_BASIC_INFO).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            ) == 0
            || basic.CreationTime <= 0
            || id.FileId.Identifier == [0; 16]
            || id.FileId.Identifier == [255; 16]
        {
            return None;
        }
        Some(FileIdentity {
            volume: format!("{volume}:{:016x}", id.VolumeSerialNumber),
            file_id: id.FileId.Identifier,
            created_ticks: basic.CreationTime as u64,
        })
    }
}
impl FileCatalog for WindowsCatalog {
    fn scan(&self, root: &Path) -> DirectorySnapshot {
        self.scan_cancellable(root, &|| false)
            .expect("unconditional scan")
    }
    fn scan_cancellable(
        &self,
        root: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<DirectorySnapshot> {
        let mut snapshot = FsCatalog.scan_cancellable(root, cancelled)?;
        let scope = volume(root);
        let links = snapshot
            .items
            .iter()
            .any(|i| i.kind == ItemKind::Shortcut)
            .then(super::shortcut_target::Inspector::new)
            .transpose()
            .ok()
            .flatten();
        for item in &mut snapshot.items {
            if cancelled() {
                return None;
            }
            if item.availability == Availability::Available {
                if let (Some(path), Some(volume)) = (item.target.file_path(), scope.as_deref()) {
                    item.metadata.identity = identity(path, volume);
                }
                if item.kind == ItemKind::Shortcut {
                    if let Some(path) = item
                        .target
                        .file_path()
                        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
                    {
                        item.metadata.shortcut = Some(links.as_ref().map_or_else(
                            || {
                                crate::domain::shortcut::ShortcutStatus::Unverified(
                                    "无法初始化快捷方式读取器".into(),
                                )
                            },
                            |inspector| inspector.inspect(path, item.metadata.size_bytes),
                        ));
                    }
                }
            }
        }
        (!cancelled()).then_some(snapshot)
    }
}
