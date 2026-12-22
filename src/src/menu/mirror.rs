//! Native presentation of an organized catalog. USER32 owns the interaction,
//! never the Shell menu: only the catalog knows how to resolve a selection.
use super::{
    Popup,
    original::owner::PopupHost,
    presenter::{Loader, Row},
};
use crate::{
    AppResult,
    failure::{HostError, HostResult},
    shell::error,
};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{Foundation::*, System::Threading::GetCurrentThreadId, UI::WindowsAndMessaging::*},
    core::PWSTR,
};

mod receipt;
use receipt::Receipt;

// USER32 sends UNINIT even for the selected page before returning its
// command. Retire the page only once navigation continues or the result
// proves it was outside the selected path.
struct Page {
    menu: HMENU,
    key: usize,
    command_start: usize,
    pending_start: usize,
    collapsed: bool,
}

struct Binding {
    menu: HMENU,
    position: u32,
    token: usize,
    stamp: usize,
}

#[derive(Default)]
struct Tree {
    // Only enabled leaves have a nonzero USER32 ID, one-based in this vector.
    commands: Vec<Option<Binding>>,
    root: HMENU,
    popup_owner: HWND,
    receipt: Option<Receipt>,
    active: Vec<HMENU>,
    trace: bool,
    visits: Vec<receipt::Visit>,
    hovered: Option<receipt::Edge>,
    reopened: Option<receipt::Edge>,
    event: u64,
    open: Vec<Page>,
    pending: Vec<(HMENU, usize)>,
    failure: Option<HostError>,
}

impl Tree {
    fn build(&mut self, rows: &[Row], enabled: bool) -> AppResult<Popup> {
        let popup = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
        if self.root.is_invalid() {
            self.root = popup.0;
            self.trace = std::env::var_os("ICON_LAYER_MENU_TRACE").as_deref() == Some("1".as_ref());
        }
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
            if row.radio {
                item.fMask |= MIIM_FTYPE;
                item.fType = MFT_RADIOCHECK;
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
                    use std::sync::atomic::{AtomicUsize, Ordering};
                    static NEXT: AtomicUsize = AtomicUsize::new(0x4d00_0001);
                    item.fMask |= MIIM_DATA;
                    item.dwItemData = NEXT.fetch_add(1, Ordering::Relaxed);
                    self.commands.push(Some(Binding {
                        stamp: item.dwItemData,
                        menu,
                        position: pos as u32,
                        token: key,
                    }));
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

    fn selected(&mut self, id: u32) -> HostResult<Option<usize>> {
        if let Some(e) = self.failure.take() {
            return Err(e);
        }
        if id == 0 {
            return Ok(None);
        }
        let receipt = self.receipt.as_ref().ok_or("菜单选择无法复核")?;
        if receipt.path.id != id || !receipt.ready() || !receipt.valid(self) {
            return Err("菜单选择无法复核".into());
        }
        Ok(Some(self.binding(id)?.token))
    }
}

struct Session<'a> {
    // Window receiving forwarded notifications, not necessarily the HWND
    // that USER32 associates with the menu loop.
    owner: HWND,
    tree: RefCell<Tree>,
    load: &'a Loader<'a>,
    close: &'a dyn Fn(usize) -> AppResult<()>,
    busy: Cell<bool>,
}

thread_local! {
    static ACTIVE: Cell<*const ()> = const { Cell::new(std::ptr::null()) };
}

pub(super) fn active(key: usize) -> bool {
    key != 0 && ACTIVE.get() as usize == key && super::ROUTE.with_borrow(Option::is_none)
}

impl Session<'_> {
    #[cfg(test)]
    fn track(&self, run: impl FnOnce() -> u32) -> AppResult<Option<usize>> {
        self.track_on(PopupHost::surface(self.owner), |_| run())
            .map_err(Into::into)
    }

    fn track_on(
        &self,
        host: PopupHost<'_>,
        run: impl FnOnce(HWND) -> u32,
    ) -> HostResult<Option<usize>> {
        if !ACTIVE.get().is_null() {
            return Err("已有菜单正在显示".into());
        }
        {
            let mut tree = self.tree.borrow_mut();
            tree.visits.clear();
            tree.hovered = None;
            tree.reopened = None;
            tree.receipt = None;
            tree.active.clear();
        }
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                ACTIVE.set(std::ptr::null());
            }
        }
        let session = std::ptr::from_ref(self).cast();
        let binding = super::original::owner::Binding::Mirror(session as usize);
        let id = host.track(binding, |popup_owner| {
            let _reset = Reset;
            self.tree.borrow_mut().popup_owner = popup_owner;
            ACTIVE.set(session);
            run(popup_owner)
        })?;
        let selected = self.tree.borrow_mut().selected(id);
        self.tree.borrow().log("return", id, selected.is_ok());
        let selected = selected?;
        self.retire(Some(id))?;
        Ok(selected)
    }

    fn retire(&self, result: Option<u32>) -> AppResult<()> {
        loop {
            let page = {
                let mut tree = self.tree.borrow_mut();
                let Some(top) = tree.open.last() else {
                    return Ok(());
                };
                if result.map_or(!top.collapsed, |id| id as usize > top.command_start) {
                    return Ok(());
                }
                let page = tree.open.pop().unwrap();
                // Never recycle a USER32 command ID within one tracking loop.
                tree.commands[page.command_start..].fill_with(|| None);
                tree.pending.truncate(page.pending_start);
                page
            };
            let count = unsafe { GetMenuItemCount(Some(page.menu)) };
            if count < 0 {
                return Err("菜单分支失效".into());
            }
            for _ in 0..count {
                unsafe { DeleteMenu(page.menu, 0, MF_BYPOSITION) }.map_err(error)?;
            }
            (self.close)(page.key)?;
        }
    }

    fn expand(&self, menu: HMENU) -> HostResult<()> {
        {
            let mut tree = self.tree.borrow_mut();
            tree.event += 1;
            tree.receipt = None;
            tree.reopened = tree.hovered.take().filter(|edge| {
                edge.2 == menu && !tree.active.contains(&menu) && !unsafe { IsMenu(menu) }.as_bool()
            });
            if !tree.active.contains(&menu) {
                tree.active.push(menu);
            }
            tree.log("init-root", 0, menu == tree.root);
        }
        self.retire(None)?;
        let key = {
            let tree = self.tree.borrow();
            if tree.open.iter().any(|p| p.menu == menu) {
                return Ok(());
            }
            let Some(&(_, key)) = tree.pending.iter().find(|(m, _)| *m == menu) else {
                return Ok(());
            };
            key
        };
        let rows = (self.load)(key)?;
        let mut tree = self.tree.borrow_mut();
        let page = Page {
            menu,
            key,
            command_start: tree.commands.len(),
            pending_start: tree.pending.len(),
            collapsed: false,
        };
        tree.open.push(page);
        tree.fill(menu, &rows, true).map_err(Into::into)
    }
}

pub(super) fn init(owner: HWND, menu: HMENU) {
    // SAFETY: only track_on installs this shared pointer, on this thread and
    // strictly inside its borrow of Session. Reset runs even on unwinding.
    let Some(session) = (unsafe { ACTIVE.get().cast::<Session<'_>>().as_ref() }) else {
        return;
    };
    // Extension callbacks may pump messages. Never enter a second loader or
    // treat a provider's own WM_INITMENUPOPUP as a new request.
    if session.owner != owner || menu.is_invalid() {
        return;
    }
    if session.busy.get() || session.tree.borrow().failure.is_some() {
        return;
    }
    session.busy.set(true);
    let result = session.expand(menu);
    session.busy.set(false);
    if let Err(e) = result {
        session.tree.borrow_mut().failure = Some(e);
        let _ = unsafe { EndMenu() };
    }
}

pub(super) fn selected(owner: HWND, w: WPARAM, l: LPARAM) {
    // SAFETY: same thread-local tracking scope as init.
    let Some(session) = (unsafe { ACTIVE.get().cast::<Session<'_>>().as_ref() }) else {
        return;
    };
    let flags = (w.0 >> 16) & 0xffff;
    if owner != session.owner || session.busy.get() || (flags == 0xffff && l.0 == 0) {
        return;
    }
    let menu = HMENU(l.0 as _);
    let id = (w.0 & 0xffff) as u32;
    let mut tree = session.tree.borrow_mut();
    tree.event += 1;
    tree.receipt = None;
    tree.hovered = None;
    if flags & (MF_POPUP | MF_SEPARATOR | MF_DISABLED | MF_GRAYED).0 as usize != 0 {
        tree.reopened = None;
        if flags & MF_POPUP.0 as usize != 0 && tree.active.contains(&menu) {
            let child = unsafe { GetSubMenu(menu, id as i32) };
            tree.hovered = Some(receipt::Edge(menu, id as i32, child));
        }
        return;
    }
    if tree
        .open
        .iter()
        .any(|page| page.collapsed && page.menu == menu)
    {
        return;
    }
    if unsafe { IsMenu(menu) }.as_bool() {
        tree.receipt = tree.witness(menu, id).ok();
    } else if tree.reopened.is_some_and(|edge| edge.2 == menu)
        && flags & (MF_OWNERDRAW | MF_HILITE).0 as usize == (MF_OWNERDRAW | MF_HILITE).0 as usize
    {
        let event = tree.event;
        let popup_owner = tree.popup_owner;
        drop(tree);
        let Some(parent) = receipt::visible_parent(popup_owner) else {
            return;
        };
        tree = session.tree.borrow_mut();
        if tree.event != event {
            return;
        }
        tree.receipt = tree.reopened_leaf(parent, menu, id).ok();
        tree.log("reopened", id, tree.receipt.is_some());
    }
    if tree.trace {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "mirror-menu select id={} flags={flags:x} ok={}",
            w.0 & 0xffff,
            tree.receipt.is_some()
        );
    }
}

pub(super) fn uninit(owner: HWND, menu: HMENU) {
    // SAFETY: same thread-local tracking scope as init.
    let Some(session) = (unsafe { ACTIVE.get().cast::<Session<'_>>().as_ref() }) else {
        return;
    };
    if owner != session.owner || session.busy.get() {
        return;
    }
    let mut tree = session.tree.borrow_mut();
    tree.event += 1;
    tree.remember(menu);
    tree.reopened = None;
    if tree
        .hovered
        .is_some_and(|edge| edge.0 == menu || edge.2 == menu)
    {
        tree.hovered = None;
    }
    tree.active.retain(|&h| h != menu);
    if let Some(mut receipt) = tree.receipt.take()
        && receipt.valid(&tree)
    {
        receipt.closed |= receipt.menu == menu;
        tree.receipt = Some(receipt);
    }
    tree.log("close", 0, tree.receipt.is_some());
    if let Some(index) = tree.open.iter().position(|p| p.menu == menu) {
        for page in &mut tree.open[index..] {
            page.collapsed = true;
        }
    }
}

#[cfg(test)]
pub(super) fn show(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    load: &Loader<'_, String>,
) -> AppResult<Option<usize>> {
    show_session(owner, at, rows, load, &|_| Ok(()))
}

pub(super) fn show_session(
    owner: HWND,
    at: POINT,
    rows: &[Row],
    load: &Loader<'_, String>,
    close: &dyn Fn(usize) -> AppResult<()>,
) -> AppResult<Option<usize>> {
    show_hosted(
        PopupHost::surface(owner),
        at,
        rows,
        &|key| load(key).map_err(HostError::from),
        close,
    )
    .map_err(Into::into)
}

pub(super) fn show_hosted(
    host: PopupHost<'_>,
    at: POINT,
    rows: &[Row],
    load: &Loader<'_>,
    close: &dyn Fn(usize) -> AppResult<()>,
) -> HostResult<Option<usize>> {
    let owner = host.surface;
    if unsafe { GetWindowThreadProcessId(owner, None) != GetCurrentThreadId() } {
        return Err("菜单窗口无效或不属于当前线程".into());
    }
    let mut tree = Tree::default();
    let root = tree.build(rows, true)?;
    let session = Session {
        owner,
        tree: RefCell::new(tree),
        load,
        close,
        busy: Cell::default(),
    };
    session.track_on(host, |popup_owner| unsafe {
        TrackPopupMenuEx(
            root.0,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            at.x,
            at.y,
            popup_owner,
            None,
        )
        .0 as u32
    })
}

#[cfg(test)]
mod tests;
