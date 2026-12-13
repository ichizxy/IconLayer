//! The native picker owns its modal loop. Retain only its interface while
//! Show runs so an owner shutdown can close it; never persist source names.
use super::*;
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows::Win32::{
    Storage::FileSystem::GetDriveTypeW,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
    UI::Shell::{Common::COMDLG_FILTERSPEC, *},
};

fn local(path: &Path) -> bool {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    matches!(components.next(),Some(Component::RootDir))
        && components.all(|p| matches!(p,Component::Normal(s) if !s.as_encoded_bytes().contains(&b':')))
        // Removable, fixed, CD or RAM disk. Exclude mapped network drives.
        && matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3 | 5 | 6)
}

pub(super) fn read(path: &Path) -> AppResult<Image> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if !matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "jpe" | "jfif" | "gif" | "bmp" | "webp" | "ico" | "tif" | "tiff"
    ) {
        return Err("请选择 PNG、JPEG、BMP、WebP、GIF、ICO 或 TIFF 图片。".into());
    }
    let path = local(path)
        .then(|| path.canonicalize().ok())
        .flatten()
        .filter(|p| local(p))
        .ok_or("请选择可读取的本地图片。")?;
    codec::open(&path)
}

impl Dialog<'_> {
    fn browse(&self) -> windows::core::Result<Option<PathBuf>> {
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(
                dialog.GetOptions()?
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_FILEMUSTEXIST
                    | FOS_DONTADDTORECENT
                    | FOS_NOCHANGEDIR
                    | FOS_NODEREFERENCELINKS,
            )?;
            dialog.SetTitle(w!("选择图标图片"))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("图片"),
                pszSpec: w!(
                    "*.png;*.jpg;*.jpeg;*.jpe;*.jfif;*.bmp;*.webp;*.gif;*.ico;*.tif;*.tiff"
                ),
            }])?;
            self.picker.replace(Some(dialog.clone()));
            let result = dialog.Show(Some(self.hwnd));
            self.picker.take();
            if result
                .as_ref()
                .is_err_and(|e| e.code() == ERROR_CANCELLED.to_hresult() || e.code() == E_ABORT)
            {
                return Ok(None);
            }
            result?;
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = OsString::from_wide(name.as_wide());
            CoTaskMemFree(Some(name.0.cast()));
            Ok(Some(path.into()))
        }
    }

    pub fn choose(&self) -> AppResult<Option<Image>> {
        let path = if crate::check::isolated() {
            // Isolated HWND probes must never enumerate real shell items.
            #[cfg(test)]
            {
                FIXTURE
                    .take()
                    .and_then(|(hwnd, path)| (hwnd == self.hwnd).then_some(path))
            }
            #[cfg(not(test))]
            {
                None
            }
        } else {
            self.browse().map_err(|e| format!("无法选择图片：{e}"))?
        };
        if self.done() {
            return Ok(None);
        }
        path.as_deref().map(read).transpose()
    }
}
