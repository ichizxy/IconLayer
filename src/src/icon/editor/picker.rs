//! The native picker owns its modal loop. Retain only its interface while
//! Show runs so an owner shutdown can close it; never persist source names.
use super::*;
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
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

// One decode or undelivered image across all editor lifetimes. A replacement
// keeps only its path while the previous decoder finishes, even after Close.
static BUSY: AtomicBool = AtomicBool::new(false);
pub(super) struct Slot;

impl Drop for Slot {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

pub(super) enum Import {
    Waiting(PathBuf),
    Reading(Receiver<(AppResult<Image>, Slot)>),
}

impl Import {
    // Each selection owns a fresh receiver. Dropping it discards even an
    // already delivered result; no worker holds a dialog pointer or HWND.
    pub fn poll(&mut self) -> Option<AppResult<Image>> {
        match self {
            Self::Waiting(path) => {
                if BUSY
                    .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                    .is_err()
                {
                    return None;
                }
                let slot = Slot;
                let path = std::mem::take(path);
                let (tx, rx) = mpsc::channel();
                if let Err(e) = std::thread::Builder::new()
                    .name("icon-import".into())
                    .spawn(move || {
                        let _ = tx.send((read(&path), slot));
                    })
                {
                    return Some(Err(format!("无法启动图片读取：{e}")));
                }
                *self = Self::Reading(rx);
                None
            }
            Self::Reading(rx) => match rx.try_recv() {
                Ok((result, _)) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("图片读取中断".into())),
            },
        }
    }
}

impl Dialog<'_> {
    fn start_import(&self, path: PathBuf) -> AppResult<()> {
        if unsafe { SetTimer(Some(self.hwnd), IMPORT_TIMER, 25, None) } == 0 {
            return Err("无法启动图片读取".into());
        }
        self.import.replace(Some(Import::Waiting(path)));
        self.status(Status::Reading);
        unsafe { SetWindowTextW(self.child(SAVE), w!("读取中…")) }.map_err(error)?;
        invalidate(self.child(SELECT));
        self.reflect(self.crop.get());
        self.poll_import()
    }

    pub fn poll_import(&self) -> AppResult<()> {
        // Show pumps owner messages too. Wait for the user's new selection
        // (or cancellation) before applying the previous one.
        if self.done() || self.picker.borrow().is_some() {
            return Ok(());
        }
        let result = self.import.borrow_mut().as_mut().and_then(Import::poll);
        let Some(result) = result else { return Ok(()) };
        self.import.take();
        invalidate(self.child(SELECT));
        unsafe {
            let _ = KillTimer(Some(self.hwnd), IMPORT_TIMER);
            SetWindowTextW(self.child(SAVE), w!("保存")).map_err(error)?;
        }
        match result {
            Ok(image) => {
                let crop = Crop::centered(image.w, image.h).ok_or("图标预览不可用")?;
                self.image.replace(image);
                self.look.borrow().forget_samples();
                self.picked.set(true);
                self.reset_to(crop);
                self.status(Status::Ready);
                unsafe {
                    let _ = SetFocus(Some(self.child(STAGE)));
                }
            }
            Err(e) => {
                self.reflect(self.crop.get());
                return Err(e);
            }
        }
        Ok(())
    }

    pub fn import_error(&self, e: String) {
        if !self.done() {
            if self.import.borrow().is_none() && self.show_error(&e) {
                return;
            }
            unsafe {
                MessageBoxW(
                    Some(self.hwnd),
                    &HSTRING::from(e),
                    w!("无法使用这张图片"),
                    MB_ICONWARNING | MB_OK,
                );
            }
        }
    }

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

    pub fn choose(&self) -> AppResult<()> {
        let path = if crate::session::isolated() {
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
        if !self.done() {
            if let Some(path) = path {
                self.start_import(path)?;
            } else if self.import.borrow().is_none() {
                self.status(Status::Idle);
            }
        }
        Ok(())
    }
}
