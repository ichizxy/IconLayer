//! Native presentation of an organized catalog. USER32 owns the interaction,
//! never the Shell menu: only the catalog knows how to resolve a selection.
use super::{Popup, presenter::Row};
use crate::{AppResult, shell::error};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{Foundation::*, System::Threading::GetCurrentThreadId, UI::WindowsAndMessaging::*},
    core::PWSTR,
};

type Loader<'a> = dyn Fn(usize) -> AppResult<Vec<Row>> + 'a;

#[derive(Default)]
struct Tree {
    // Only enabled leaves have a nonzero USER32 ID, one-based in this vector.
    commands: Vec<usize>,
    pending: Vec<(HMENU, usize)>,
    failure: Option<String>,
}

impl Tree {
    fn build(&mut self, rows: &[Row], enabled: bool) -> AppResult<Popup> {
        let popup = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
        self.fill(popup.0, rows, enabled)?;
        Ok(popup)
    }

    fn fill(&mut self, menu: HMENU, rows: &[Row], parent_enabled: bool) -> AppResult<()> {
        for (pos, row) in rows.iter().enumerate() {
            if row.separator() {
                unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, None) }.map_err(error)?;
                continue;
            }
            let enabled = parent_enabled && row.enabled();
            let mut item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as _,
                fMask: MIIM_STRING | MIIM_STATE | MIIM_ID,
                fState: if enabled { MFS_ENABLED } else { MFS_GRAYED },
                ..Default::default()
            };
            if row.checked {
                item.fState |= MFS_CHECKED;
            }
            if row.default_item {
                item.fState |= MFS_DEFAULT;
            }
            // The original query owns the bitmap. Never copy callback markers
            // or attach an original submenu to this independently owned tree.
            if !row.bitmap.is_invalid() && row.bitmap.0 as usize > HBMMENU_POPUP_MINIMIZE.0 as usize
            {
                item.fMask |= MIIM_BITMAP;
                item.hbmpItem = row.bitmap;
            }
            let child = if row.submenu() {
                // A lazy user folder's complete page includes its static
                // children. Append it once, not on top of those children.
                let children = if row.lazy.is_some() {
                    &[][..]
                } else {
                    &row.children
                };
                let popup = self.build(children, enabled)?;
                if enabled && let Some(key) = row.lazy {
                    self.pending.push((popup.0, key));
                }
                item.fMask |= MIIM_SUBMENU;
                item.hSubMenu = popup.0;
                Some(popup)
            } else {
                if enabled && let Some(key) = row.command {
                    self.commands.push(key);
                    item.wID = u32::try_from(self.commands.len()).map_err(|_| "菜单命令过多")?;
                }
                None
            };
            let (caption, hint) = row.parts();
            let mut text: Vec<u16> = caption.encode_utf16().collect();
            if !hint.is_empty() {
                text.push(b'\t'.into());
                text.extend(hint.encode_utf16());
            }
            text.push(0);
            item.dwTypeData = PWSTR(text.as_mut_ptr());
            unsafe { InsertMenuItemW(menu, pos as u32, true, &item) }.map_err(error)?;
            std::mem::forget(child); // DestroyMenu on the parent is now recursive.
        }
        Ok(())
    }

    fn selected(&mut self, id: u32) -> AppResult<Option<usize>> {
        if let Some(e) = self.failure.take() {
            return Err(e);
        }
        if id == 0 {
            return Ok(None);
        }
        let key = self.commands.get(id as usize - 1).ok_or("未知的菜单命令")?;
        Ok(Some(*key))
    }
}

struct Session<'a> {
    owner: HWND,
    tree: RefCell<Tree>,
    load: &'a Loader<'a>,
}

thread_local! {
    static ACTIVE: Cell<*const ()> = const { Cell::new(std::ptr::null()) };
}

impl Session<'_> {
    fn track(&self, run: impl FnOnce() -> u32) -> AppResult<Option<usize>> {
        if !ACTIVE.get().is_null() {
            return Err("已有菜单正在显示".into());
        }
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                ACTIVE.set(std::ptr::null());
            }
        }
        let id = {
            let _reset = Reset;
            ACTIVE.set(std::ptr::from_ref(self).cast());
            run()
        };
        self.tree.borrow_mut().selected(id)
    }
}

pub(super) fn init(owner: HWND, menu: HMENU) {
    // SAFETY: only track installs this shared pointer, on this thread and
    // strictly inside its borrow of Session. Reset runs even on unwinding.
    let Some(session) = (unsafe { ACTIVE.get().cast::<Session<'_>>().as_ref() }) else {
        return;
    };
    // Extension callbacks may pump messages. Never enter a second loader or
    // treat a provider's own WM_INITMENUPOPUP as a new request.
    if session.owner != owner || menu.is_invalid() {
        return;
    }
    let Ok(mut tree) = session.tree.try_borrow_mut() else {
        return;
    };
    if tree.failure.is_some() {
        return;
    }
    let Some(pos) = tree.pending.iter().position(|(popup, _)| *popup == menu) else {
        return;
    };
    let (_, key) = tree.pending.swap_remove(pos);
    if let Err(e) = (session.load)(key).and_then(|rows| tree.fill(menu, &rows, true)) {
        tree.failure = Some(e);
        drop(tree);
        let _ = unsafe { EndMenu() };
    }
}

pub(super) fn show(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    load: &Loader<'_>,
) -> AppResult<Option<usize>> {
    if unsafe { GetWindowThreadProcessId(owner, None) != GetCurrentThreadId() } {
        return Err("菜单窗口无效或不属于当前线程".into());
    }
    let mut tree = Tree::default();
    let root = tree.build(rows, true)?;
    let session = Session {
        owner,
        tree: RefCell::new(tree),
        load,
    };
    session.track(|| unsafe {
        TrackPopupMenuEx(
            root.0,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            at.x,
            at.y,
            owner,
            None,
        )
        .0 as u32
    })
}

#[cfg(test)]
mod tests;
