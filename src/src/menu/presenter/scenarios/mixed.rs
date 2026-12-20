//! A lazy loader can pump USER32 while its painted parent remains alive.
//! Borrow a fixture branch, never a Shell menu. The loader can return rows,
//! not a command receipt: record the selection here without dispatching it.
use super::*;
use crate::menu::{Popup, probe::windows as native_windows};
use std::{cell::Cell, rc::Rc};
use windows::core::w;

const LEAF: u32 = 37;

struct Watch {
    parent: HWND,
    owner: HWND,
    menu: HMENU,
    timer: usize,
    start: Instant,
    select: bool,
    sent: Cell<bool>,
    capture: Cell<&'static str>,
    failure: Cell<Option<String>>,
}

thread_local! {
    static ACTIVE: Cell<Option<Rc<Watch>>> = const { Cell::new(None) };
}

impl Watch {
    fn step(&self) -> AppResult<()> {
        ensure!(self.start.elapsed() < Duration::from_secs(4));
        if self.sent.get() {
            return Ok(());
        }
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as _,
            ..Default::default()
        };
        unsafe {
            GetGUIThreadInfo(GetCurrentThreadId(), &mut gui).map_err(error)?;
            let popups = native_windows();
            if !gui.flags.contains(GUI_INMENUMODE) || popups.is_empty() {
                return Ok(());
            }
            ensure!(gui.hwndMenuOwner == self.owner && gui.hwndFocus == self.owner);
            ensure!(IsWindowVisible(self.parent).as_bool());
            ensure!(popups.len() == 1);
            let popup = popups[0];
            let mut bar = MENUBARINFO {
                cbSize: size_of::<MENUBARINFO>() as _,
                ..Default::default()
            };
            GetMenuBarInfo(popup, OBJID_CLIENT, 0, &mut bar).map_err(error)?;
            ensure!(bar.hMenu == self.menu && GetMenuItemID(self.menu, 0) == LEAF);
            let capture = GetCapture();
            ensure!(capture.is_invalid() || capture == popup || capture == self.owner);
            let state = GetMenuState(self.menu, 0, MF_BYPOSITION);
            ensure!(state != u32::MAX && state & (MF_DISABLED | MF_GRAYED).0 == 0);
            // As in the native probe, Home alone need not enter keyboard mode.
            // Navigate the sole row until USER32 reports it highlighted.
            let key = if state & MF_HILITE.0 == 0 {
                VK_DOWN
            } else {
                self.capture.set(if capture == self.owner {
                    "owner"
                } else if capture == popup {
                    "popup"
                } else {
                    "none"
                });
                self.sent.set(true);
                if self.select { VK_RETURN } else { VK_ESCAPE }
            };
            PostMessageW(
                Some(self.owner),
                WM_KEYDOWN,
                WPARAM(key.0 as usize),
                LPARAM(1),
            )
            .map_err(error)
        }
    }
}

unsafe extern "system" fn tick(parent: HWND, _: u32, timer: usize, _: u32) {
    // No active watch during reentrant calls from GetMenuBarInfo.
    let Some(watch) = ACTIVE.take() else { return };
    if watch.parent == parent
        && watch.timer == timer
        && let Err(e) = watch.step()
    {
        watch.failure.set(Some(e));
        let _ = unsafe { EndMenu() };
    }
    ACTIVE.set(Some(watch));
}

fn track(owner: HWND, parent: HWND, root: HMENU, at: POINT, attempt: usize) -> AppResult<u32> {
    ensure!(crate::check::isolated() && native_windows().is_empty());
    unsafe {
        ensure!(GetFocus() == owner && GetCapture().is_invalid());
        let menu = GetSubMenu(root, 0);
        ensure!(IsMenu(menu).as_bool());
        let timer = 0x7210 + attempt;
        let watch = Rc::new(Watch {
            parent,
            owner,
            menu,
            timer,
            start: Instant::now(),
            select: attempt == 2,
            sent: Cell::default(),
            capture: Cell::default(),
            failure: Cell::default(),
        });
        ensure!(SetTimer(Some(parent), timer, 60, Some(tick)) != 0);
        ACTIVE.set(Some(watch.clone()));
        let result = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_NONOTIFY).0,
            at.x,
            at.y,
            owner,
            None,
        )
        .0 as u32;
        ACTIVE.take();
        KillTimer(Some(parent), timer).map_err(error)?;
        if let Some(e) = watch.failure.take() {
            return Err(e);
        }
        ensure!(watch.sent.get() && native_windows().is_empty());
        ensure!(
            GetFocus() == owner && GetCapture().is_invalid() && IsWindowVisible(parent).as_bool()
        );
        ensure!(GetSubMenu(root, 0) == menu && GetMenuItemID(menu, 0) == LEAF);
        ensure!(result == if watch.select { LEAF } else { 0 });
        println!(
            "mixed: attempt={attempt} owner_focus=true highlighted=true capture={} capture_free_after=true",
            watch.capture.get()
        );
        Ok(result)
    }
}

#[test]
#[ignore = "private desktop, painted parent and fixture HMENU only"]
fn private_mixed_popup() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::settings::private_session(|owner| {
        ensure!(crate::check::isolated());
        let (root, branch) = unsafe {
            let _ = ShowWindow(owner, SW_SHOWNORMAL);
            if !IsWindowVisible(owner).as_bool() {
                let _ = ShowWindow(owner, SW_SHOWNORMAL);
            }
            let _ = SetFocus(Some(owner));
            let root = Popup(CreatePopupMenu().map_err(error)?);
            let child = Popup(CreatePopupMenu().map_err(error)?);
            AppendMenuW(child.0, MF_STRING, LEAF as usize, w!("Leaf")).map_err(error)?;
            AppendMenuW(root.0, MF_POPUP, child.0.0 as usize, w!("Branch")).map_err(error)?;
            let branch = child.0;
            std::mem::forget(child); // ownership transferred to root
            (root, branch)
        };
        let rows = [
            Row {
                label: "Branch".into(),
                enabled: true,
                lazy: Some(1),
                ..Row::default()
            },
            item("Sibling", 0),
        ];
        let work = Layout::physical()?.monitors[0].work;
        let at = POINT {
            x: work.left + 50,
            y: work.top + 50,
        };
        let session = Session::open(owner, at, &rows, Style(Mode::Custom))?;
        let parent = session.stack[0].hwnd;
        let row = session.stack[0].panel.layout.item(0);
        let anchor = POINT {
            x: row.right,
            y: row.top,
        };
        let opened = Cell::new(0);
        let closed = Cell::new(0);
        let choices = Cell::new(0usize);
        let load = |id| {
            ensure!(id == 1 && opened.get() == closed.get() && opened.get() < 2);
            opened.set(opened.get() + 1);
            if track(owner, parent, root.0, anchor, opened.get())? != 0 {
                choices.set(choices.get() + 1);
            }
            Ok(vec![])
        };
        let close = |id| {
            ensure!(id == 1 && native_windows().is_empty() && opened.get() == closed.get() + 1);
            closed.set(closed.get() + 1);
            Ok(())
        };
        let mut session = session.with_loader(&load).with_close(&close);
        ensure!(session.press_key(&|| true, VK_HOME)? == Continue(()));
        for attempt in 1..=2 {
            ensure!(session.press_key(&|| true, VK_RIGHT)? == Continue(()));
            ensure!(closed.get() == attempt && choices.get() == attempt - 1);
            ensure!(session.stack.len() == 1 && session.stack[0].panel.layout.selected == Some(0));
            inspect(&session.stack[0], false)?;
        }
        ensure!(session.press_key(&|| true, VK_ESCAPE)? == Break(None));
        drop(session);
        let handle = root.0;
        drop(root);
        unsafe {
            ensure!(!IsMenu(handle).as_bool() && !IsMenu(branch).as_bool());
            ensure!(!IsWindow(Some(parent)).as_bool() && native_windows().is_empty());
            ensure!(GetFocus() == owner && GetCapture().is_invalid());
        }
        println!("mixed: fixture opens=2 closes=2 selections=1 parent_choices=0 dispatches=0");
        Ok(())
    })
}
