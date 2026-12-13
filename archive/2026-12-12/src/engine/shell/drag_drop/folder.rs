//! Bind the displayed Shell object itself, including installed drop handlers.
use super::{NativeKind, Result, TRANSFER, data, resolve, source};
use crate::{desktop::Pidl, input::Modifiers, shell::operation_cancelled};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, POINTL, S_OK},
        System::{
            Com::IDataObject,
            Ole::*,
            SystemServices::{
                MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS, SFGAO_DROPTARGET,
                SFGAO_FILESYSTEM, SFGAO_FOLDER, SFGAO_LINK,
            },
        },
        UI::Shell::*,
    },
    core::Interface,
};

#[derive(Clone)]
pub(crate) struct NativeTarget {
    pub(crate) kind: NativeKind,
    handler: IDropTarget,
    pub(crate) observe: Option<std::rc::Rc<super::ObserveDrop>>,
}

impl NativeTarget {
    /// The wallpaper represents the *contents* of the directory. Ask its own
    /// folder view, not its parent for the UI of a selected child icon.
    pub(crate) fn directory_background(window: HWND, directory: &Path) -> Result<Self> {
        let item = resolve(directory)?;
        let folder: IShellFolder = unsafe { item.BindToHandler(None, &BHID_SFObject)? };
        Ok(Self {
            kind: NativeKind::ShellItem,
            handler: unsafe { folder.CreateViewObject(window)? },
            observe: None,
        })
    }

    pub(crate) fn bind(window: HWND, item: &IShellItem) -> Result<Self> {
        unsafe {
            let flags = item.GetAttributes(SFGAO_DROPTARGET | SFGAO_LINK)?;
            if !flags.contains(SFGAO_DROPTARGET) {
                return Err("Shell 项目不接收投放".into());
            }
            let pidl = Pidl(SHGetIDListFromObject(item)?);
            let bin = Pidl(SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, None)?);
            let kind = if ILIsEqual(pidl.0, bin.0).as_bool() {
                NativeKind::RecycleBin
            } else if flags.contains(SFGAO_LINK) {
                shortcut_kind(window, item, &bin)?
            } else {
                NativeKind::ShellItem
            };
            // For ordinary shortcuts use their own handler (it owns arguments
            // and shell verbs); for bin aliases bind the verified bin itself.
            let handler = bind_handler(
                window,
                if kind == NativeKind::RecycleBin {
                    &bin
                } else {
                    &pidl
                },
            )?;
            Ok(Self {
                kind,
                handler,
                observe: None,
            })
        }
    }

    pub(super) fn hover(&self) -> NativeHover {
        NativeHover {
            target: self.handler.clone(),
            entered: false,
        }
    }
    pub(super) fn same_handler(&self, other: &Self) -> bool {
        self.kind == other.kind && self.handler.as_raw() == other.handler.as_raw()
    }
}

// SFGAO_DROPTARGET alone is insufficient: many ordinary files advertise it
// yet return E_NOTIMPL for IDropTarget. A .lnk can even return a forwarding
// IDropTarget which only discovers the missing handler during DragEnter.
fn bind_handler(window: HWND, pidl: &Pidl) -> Result<IDropTarget> {
    unsafe {
        let mut child = std::ptr::null_mut();
        let parent: IShellFolder = SHBindToParent(pidl.0, Some(&mut child))?;
        Ok(parent.GetUIObjectOf(window, &[child], None)?)
    }
}

fn shortcut_kind(window: HWND, item: &IShellItem, bin: &Pidl) -> Result<NativeKind> {
    let mut item = item.clone();
    let mut visited: Vec<Pidl> = Vec::new();
    unsafe {
        while let Ok(link) = item.BindToHandler::<_, IShellLinkW>(None, &BHID_SFUIObject) {
            // Inspect saved PIDLs only: never Resolve(), launch or search for
            // a missing target. Other shortcut providers own their own policy.
            let Some(pidl) = link.GetIDList().ok().map(Pidl).filter(|p| !p.0.is_null()) else {
                break;
            };
            if ILIsEqual(pidl.0, bin.0).as_bool() {
                return Ok(NativeKind::RecycleBin);
            }
            if visited
                .iter()
                .any(|prev| ILIsEqual(prev.0, pidl.0).as_bool())
            {
                return Err("快捷方式目标循环".into());
            }
            item = SHCreateItemFromIDList(pidl.0)?;
            if !item.GetAttributes(SFGAO_LINK)?.contains(SFGAO_LINK) {
                bind_handler(window, &pidl)?;
                break;
            }
            visited.push(pidl);
        }
    }
    Ok(NativeKind::ShellItem)
}

pub(super) struct NativeHover {
    target: IDropTarget,
    entered: bool,
}

impl NativeHover {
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
        Ok(self
            .finish_accepted(data, point, keys, allowed)?
            .unwrap_or(DROPEFFECT_NONE))
    }

    pub fn finish_accepted(
        &mut self,
        data: &IDataObject,
        point: POINTL,
        keys: MODIFIERKEYS_FLAGS,
        allowed: DROPEFFECT,
    ) -> Result<Option<DROPEFFECT>> {
        if !self.entered || allowed == DROPEFFECT_NONE {
            return Ok(None);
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
        super::placement_trace(format_args!(
            "native-return hr=0x{:08x} effect={}",
            status.0, effect.0
        ));
        if status == S_OK {
            return Ok(Some(effect & allowed));
        }
        if let Err(error) = status.ok()
            && !operation_cancelled(&error)
        {
            return Err(error.into());
        }
        Ok(None)
    }
}

impl Drop for NativeHover {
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
    folder: NativeHover,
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
        // The sample preview is restricted to its own real directories.
        let required = SFGAO_FILESYSTEM | SFGAO_FOLDER;
        let flags = unsafe { folder.GetAttributes(required | SFGAO_LINK)? };
        if !flags.contains(required) || flags.contains(SFGAO_LINK) {
            return Err("目标不是实际目录".into());
        }
        let (data, allowed) = source::payload(items)?;
        Ok(Self {
            data,
            folder: NativeTarget::bind(window, folder)?.hover(),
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
