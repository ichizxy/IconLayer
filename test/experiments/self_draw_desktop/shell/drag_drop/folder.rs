//! A real directory's native IDropTarget. Source allowance is input, not a
//! fabricated effect; selection and I/O remain with the Shell.
use super::{Result, TRANSFER, data, resolve, source};
use crate::{desktop::Pidl, input::Modifiers, shell::operation_cancelled};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, POINTL, S_OK},
        System::{
            Com::IDataObject,
            Ole::*,
            SystemServices::{
                MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS, SFGAO_FILESYSTEM,
                SFGAO_FOLDER, SFGAO_LINK,
            },
        },
        UI::Shell::*,
    },
    core::Interface,
};

pub(super) struct NativeFolder {
    target: IDropTarget,
    entered: bool,
}

impl NativeFolder {
    pub fn new(window: HWND, folder: &IShellItem) -> Result<Self> {
        let actual_folder = SFGAO_FILESYSTEM | SFGAO_FOLDER;
        let attributes = unsafe { folder.GetAttributes(actual_folder | SFGAO_LINK)? };
        if !attributes.contains(actual_folder) || attributes.contains(SFGAO_LINK) {
            return Err("目标不是实际目录".into());
        }
        let pidl = Pidl(unsafe { SHGetIDListFromObject(folder)? });
        let mut child = std::ptr::null_mut();
        let parent: IShellFolder = unsafe { SHBindToParent(pidl.0, Some(&mut child))? };
        let target = unsafe { parent.GetUIObjectOf(window, &[child], None)? };
        Ok(Self {
            target,
            entered: false,
        })
    }

    pub fn update(
        &mut self,
        data: &IDataObject,
        point: POINTL,
        keys: MODIFIERKEYS_FLAGS,
        allowed: DROPEFFECT,
    ) -> Result<DROPEFFECT> {
        if allowed == DROPEFFECT_NONE {
            return Ok(DROPEFFECT_NONE);
        }
        let mut effect = allowed;
        unsafe {
            if !self.entered {
                self.target.DragEnter(data, keys, point, &mut effect)?;
                self.entered = true;
            } else {
                self.target.DragOver(keys, point, &mut effect)?;
            }
        }
        Ok(effect & allowed)
    }

    pub fn finish(
        &mut self,
        data: &IDataObject,
        point: POINTL,
        keys: MODIFIERKEYS_FLAGS,
        allowed: DROPEFFECT,
    ) -> Result<DROPEFFECT> {
        if !self.entered || allowed == DROPEFFECT_NONE {
            return Ok(DROPEFFECT_NONE);
        }
        self.entered = false;
        let mut effect = allowed;
        // The generated convenience method erases successful HRESULTs,
        // including DRAGDROP_S_CANCEL. Keep the target's actual result.
        let status = unsafe {
            (self.target.vtable().Drop)(
                self.target.as_raw(),
                data.as_raw(),
                keys,
                point,
                &mut effect,
            )
        };
        if status == S_OK {
            return Ok(effect & allowed);
        }
        if let Err(error) = status.ok()
            && !operation_cancelled(&error)
        {
            return Err(error.into());
        }
        Ok(DROPEFFECT_NONE)
    }
}

impl Drop for NativeFolder {
    fn drop(&mut self) {
        if self.entered {
            unsafe {
                let _ = self.target.DragLeave();
            }
        }
    }
}

/// Non-modal native folder hover retained by the restricted fixture, and by
/// callers that already own an in-app gesture rather than an OLE data source.
pub(crate) struct FolderDrag {
    data: IDataObject,
    folder: NativeFolder,
    allowed: DROPEFFECT,
}

impl FolderDrag {
    pub fn new(window: HWND, paths: &[PathBuf], folder: &Path) -> Result<Self> {
        let items = paths
            .iter()
            .map(|p| resolve(p))
            .collect::<Result<Vec<_>>>()?;
        Self::from_items(window, &items, &resolve(folder)?)
    }

    pub fn from_items(window: HWND, items: &[IShellItem], folder: &IShellItem) -> Result<Self> {
        let (data, allowed) = source::payload(items)?;
        Ok(Self {
            data,
            folder: NativeFolder::new(window, folder)?,
            allowed,
        })
    }

    pub fn update(&mut self, point: POINT, mods: Modifiers) -> Result<DROPEFFECT> {
        self.folder.update(
            &self.data,
            position(point),
            mouse_keys(mods, true),
            self.allowed,
        )
    }

    pub fn finish(mut self, point: POINT, mods: Modifiers) -> Result<DROPEFFECT> {
        let negotiated = self.update(point, mods)?;
        if negotiated == DROPEFFECT_NONE {
            return Ok(DROPEFFECT_NONE);
        }
        let effect = self.folder.finish(
            &self.data,
            position(point),
            mouse_keys(mods, false),
            negotiated,
        )?;
        // This is the UI's logical result, not feedback to an external
        // source. An optimized move already removed the old directory entry.
        Ok(data::effect(&self.data, CFSTR_LOGICALPERFORMEDDROPEFFECT)
            .or_else(|| data::effect(&self.data, CFSTR_PERFORMEDDROPEFFECT))
            .unwrap_or(effect)
            & self.allowed
            & TRANSFER)
    }
}

fn position(point: POINT) -> POINTL {
    POINTL {
        x: point.x,
        y: point.y,
    }
}

fn mouse_keys(mods: Modifiers, pressed: bool) -> MODIFIERKEYS_FLAGS {
    let mut result = MODIFIERKEYS_FLAGS(0);
    if mods.ctrl || mods.alt {
        result |= MK_CONTROL;
    }
    if mods.shift || mods.alt {
        result |= MK_SHIFT;
    }
    if pressed {
        result |= MK_LBUTTON;
    }
    result
}
