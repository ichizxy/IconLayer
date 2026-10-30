//! Native file/folder selection only. Parsing and writing run through the
//! application service after the modal picker returns, never in a UI callback.
use crate::application::AppResult;
use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
    core::w,
};
pub(super) fn choose(
    owner: windows_sys::Win32::Foundation::HWND,
    export: bool,
) -> AppResult<Option<PathBuf>> {
    select(owner, export, false)
}
pub(super) fn image(owner: windows_sys::Win32::Foundation::HWND) -> AppResult<Option<PathBuf>> {
    select(owner, false, true)
}
fn select(
    owner: windows_sys::Win32::Foundation::HWND,
    export: bool,
    image: bool,
) -> AppResult<Option<PathBuf>> {
    let _dpi = super::window::DpiContext::per_monitor();
    // The owning workspace holds an STA. COM pointers and chosen path buffers
    // remain on this UI thread and are freed before returning.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_DONTADDTORECENT
                | if export {
                    FOS_PICKFOLDERS
                } else {
                    FOS_FILEMUSTEXIST
                },
        )?;
        if export {
            dialog.SetTitle(w!("选择主题导出文件夹（创建新文件）"))?;
        } else if image {
            dialog.SetTitle(w!("选择盒子背景图片（保留原文件）"))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("背景图片 (PNG/JPEG/BMP)"),
                pszSpec: w!("*.png;*.jpg;*.jpeg;*.bmp"),
            }])?;
        } else {
            dialog.SetTitle(w!("导入外观主题"))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("桌面整理主题 (*.deskbox-theme)"),
                pszSpec: w!("*.deskbox-theme"),
            }])?;
        }
        match dialog.Show(Some(HWND(owner))) {
            Ok(()) => {}
            Err(error) if error.code().0 as u32 == 0x800704c7 => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let data = name.as_wide().to_vec();
        CoTaskMemFree(Some(name.0.cast()));
        use std::os::windows::ffi::OsStringExt;
        Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(&data))))
    }
}
