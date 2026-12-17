//! The menu verifies the provider and offset. Only this adapter constructs
//! the native call, keeping owned UTF-16 storage alive until COM returns.
use crate::{model::Mods, snapshot::Bound};
use windows::{
    Win32::{
        Foundation::{HWND, POINT},
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, PCSTR, PCWSTR, Result},
};

/// A popup carries the actual request, not an independently supplied
/// working directory. A direct Properties request has no popup state.
pub(crate) enum Origin<'a> {
    Popup {
        at: POINT,
        keys: Mods,
        dir: &'a Bound,
        items: &'a [Bound],
    },
    // Ctrl is part of the shortcut, not a drop-effect override. A key
    // command also has no meaningful mouse invocation point.
    Keyboard {
        background: Option<&'a Bound>,
    },
    Properties,
}

/// Keep a numeric offset paired with the provider that issued it.
pub(crate) struct Verb<'a> {
    pub context: &'a IContextMenu,
    pub owner: HWND,
    pub offset: u32,
    pub origin: Origin<'a>,
}

impl Verb<'_> {
    pub fn mask(&self) -> u32 {
        let mut mask = SEE_MASK_UNICODE;
        if let Origin::Popup { keys, .. } = &self.origin {
            mask |= CMIC_MASK_PTINVOKE;
            if keys.ctrl {
                mask |= CMIC_MASK_CONTROL_DOWN;
            }
            if keys.shift {
                mask |= CMIC_MASK_SHIFT_DOWN;
            }
        }
        mask
    }

    pub fn invoke(self) -> Result<()> {
        // Only background verbs expand %V from the invocation directory.
        // Selection providers already have their PIDLs.
        let (at, directory) = match &self.origin {
            Origin::Properties => (POINT::default(), None),
            Origin::Keyboard { background } => (
                POINT::default(),
                background.map(|dir| HSTRING::from(dir.source.as_os_str())),
            ),
            Origin::Popup {
                at, dir, items: [], ..
            } => (*at, Some(HSTRING::from(dir.source.as_os_str()))),
            Origin::Popup { at, .. } => (*at, None),
        };
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: self.mask(),
            hwnd: self.owner,
            lpVerb: PCSTR(self.offset as _),
            lpVerbW: PCWSTR(self.offset as _),
            lpDirectoryW: directory
                .as_ref()
                .map_or(PCWSTR::null(), |dir| PCWSTR(dir.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: at,
            ..Default::default()
        };
        unsafe { self.context.InvokeCommand((&raw const info).cast()) }
    }
}

pub(crate) fn open_with(owner: HWND, item: &Bound) -> Result<()> {
    let path = HSTRING::from(item.source.as_os_str());
    let info = OPENASINFO {
        pcszFile: PCWSTR(path.as_ptr()),
        oaifInFlags: OAIF_EXEC,
        ..Default::default()
    };
    unsafe { SHOpenWithDialog(Some(owner), &info) }
}

pub(crate) fn empty_bin(owner: HWND) -> Result<()> {
    unsafe { SHEmptyRecycleBinW(Some(owner), PCWSTR::null(), 0) }
}
