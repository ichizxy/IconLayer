use crate::application::AppResult;
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
    core::{PCWSTR, w},
};

pub(in crate::platform::windows) fn choose(directory: &Path) -> AppResult<Option<PathBuf>> {
    let _dpi = super::window::DpiContext::per_monitor();
    // SAFETY: the workspace owns an STA for the entire modal call. COM objects
    // remain on that UI thread; the allocated display name is freed exactly once.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(w!("恢复本地备份"))?;
        dialog.SetOptions(FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("桌面整理备份 (*.json)"),
            pszSpec: w!("*.json"),
        }])?;
        let directory: Vec<_> = directory.as_os_str().encode_wide().chain(Some(0)).collect();
        if let Ok(folder) =
            SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(directory.as_ptr()), None)
        {
            let _ = dialog.SetDefaultFolder(&folder);
        }
        match dialog.Show(None) {
            Ok(()) => {}
            Err(error) if error.code().0 as u32 == 0x800704c7 => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let item = dialog.GetResult()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        // Preserve UTF-16 paths rather than round-tripping through lossy UTF-8.
        let value = name.as_wide().to_vec();
        CoTaskMemFree(Some(name.0.cast()));
        use std::os::windows::ffi::OsStringExt;
        Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(&value))))
    }
}
