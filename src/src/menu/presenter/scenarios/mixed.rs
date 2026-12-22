//! The painted parent and USER32 popup share one inert COM provider and selection.
use super::*;
use crate::menu::{
    catalog::tests::{Mutation, menu, request, shellcheck::with_owner},
    probe::windows as native_windows,
    *,
};
use std::{cell::Cell, rc::Rc};
use windows::core::w;

const LEAF: u32 = 3;

#[derive(Clone, Copy, Debug)]
enum Exit {
    Sibling(Point),
    Outside,
    Blur,
}

pub(in crate::menu) fn sample() -> Option<(Point, bool)> {
    POINTER.get()
}

struct Watch {
    exit: Option<Exit>,
    parent: HWND,
    owner: HWND,
    menu: HMENU,
    timer: usize,
    start: Instant,
    select: bool,
    moved: Cell<bool>,
    sent: Cell<bool>,
    capture: Cell<&'static str>,
    failure: Cell<Option<String>>,
}

thread_local! {
    static POINTER: Cell<Option<(Point, bool)>> = const { Cell::new(None) };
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
            self.capture.set(if capture == self.owner {
                "owner"
            } else if capture == popup {
                "popup"
            } else {
                "none"
            });
            if let Some(exit) = self.exit {
                if !self.moved.replace(true) {
                    let mut r = RECT::default();
                    GetWindowRect(popup, &mut r).map_err(error)?;
                    let point = Point {
                        x: (r.left + r.right) / 2,
                        y: (r.top + r.bottom) / 2,
                    };
                    ensure!(
                        WindowFromPoint(POINT {
                            x: point.x,
                            y: point.y
                        }) == popup
                    );
                    POINTER.set(Some((point, matches!(exit, Exit::Sibling(_)))));
                    return Ok(());
                }
                self.sent.set(true);
                match exit {
                    Exit::Sibling(p) => {
                        ensure!(WindowFromPoint(POINT { x: p.x, y: p.y }) == self.parent);
                        POINTER.set(Some((p, true)));
                    }
                    Exit::Outside => POINTER.set(Some((Point { x: 2, y: 2 }, true))),
                    Exit::Blur => {
                        let _ = SetFocus(None);
                        ensure!(GetFocus() != self.owner);
                    }
                }
                return Ok(());
            }
            if !self.moved.replace(true) {
                for hwnd in [popup, self.parent, popup, self.parent] {
                    PostMessageW(Some(hwnd), WM_MOUSEMOVE, WPARAM(0), LPARAM(0x000c000c))
                        .map_err(error)?;
                }
                return Ok(());
            }
            let state = GetMenuState(self.menu, 0, MF_BYPOSITION);
            ensure!(state != u32::MAX && state & (MF_DISABLED | MF_GRAYED).0 == 0);
            // As in the native probe, Home alone need not enter keyboard mode.
            // Navigate the sole row until USER32 reports it highlighted.
            let key = if state & MF_HILITE.0 == 0 {
                VK_DOWN
            } else {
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

fn track(
    owner: HWND,
    parent: HWND,
    menu: HMENU,
    attempt: usize,
    exit: Option<Exit>,
    run: impl FnOnce() -> crate::failure::HostResult<presenter::Local>,
) -> crate::failure::HostResult<presenter::Local> {
    ensure!(crate::session::isolated() && native_windows().is_empty());
    unsafe {
        ensure!(GetFocus() == owner && GetCapture().is_invalid());
        let timer = 0x7210 + attempt;
        let watch = Rc::new(Watch {
            exit,
            parent,
            owner,
            menu,
            timer,
            start: Instant::now(),
            select: attempt == 2,
            moved: Cell::default(),
            sent: Cell::default(),
            capture: Cell::default(),
            failure: Cell::default(),
        });
        ensure!(SetTimer(Some(parent), timer, 60, Some(tick)) != 0);
        ACTIVE.set(Some(watch.clone()));

        let result = run();
        ACTIVE.take();
        KillTimer(Some(parent), timer).map_err(error)?;
        if let Some(e) = watch.failure.take() {
            return Err(e.into());
        }
        if matches!(exit, Some(Exit::Blur)) {
            let _ = SetFocus(Some(owner));
        }
        let choice = result?;
        ensure!(watch.sent.get() && native_windows().is_empty());
        ensure!(
            GetFocus() == owner && GetCapture().is_invalid() && IsWindowVisible(parent).as_bool()
        );
        println!("mixed: attempt={attempt} capture={}", watch.capture.get());
        Ok(choice)
    }
}

#[test]
#[ignore = "private non-input desktop; inert COM provider"]
fn private_mixed_popup() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::private(|| {
        with_owner("LocalPopup", |owner| {
            let dir = Bound::directory(&crate::fixture::project_target()?)?;
            let req = Request {
                owner,
                mode: Mode::Custom,
                at: POINT { x: 64, y: 64 },
                ..request(&dir)
            };
            for (case, (select, accept, revoke, transient)) in [
                (false, false, false, None),
                (false, false, false, None),
                (false, false, false, None),
                (false, false, false, Some(Mutation::Append)),
                (false, false, false, Some(Mutation::Replace)),
                (false, false, false, Some(Mutation::Reenter(owner))),
                (false, false, false, None),
                (true, true, false, None),
                (true, false, false, None),
                (true, true, true, None),
            ]
            .into_iter()
            .enumerate()
            {
                let (shell, trace) = menu()?;
                trace.transient.set(transient);
                let root = shell.popup.0;
                let child = unsafe {
                    let child = GetSubMenu(root, 1);
                    AppendMenuW(child, MF_STRING, LEAF as _, w!("Leaf")).map_err(error)?;
                    SetMenuItemInfoW(
                        child,
                        0,
                        true,
                        &MENUITEMINFOW {
                            cbSize: size_of::<MENUITEMINFOW>() as _,
                            fMask: MIIM_BITMAP,
                            hbmpItem: HBMMENU_CALLBACK,
                            ..Default::default()
                        },
                    )
                    .map_err(error)?;
                    child
                };
                let policy = files::Policy::shell(Arrangement::default());
                let mut catalog = Catalog::session(&req, &shell, &policy)?;
                let rows = std::mem::take(&mut catalog.rows);
                let session = Session::open(owner, req.at, &rows, Style(Mode::Custom))?;
                let parent = session.stack[0].hwnd;
                let first = center(session.stack[0].panel.layout.item(0));
                let second = center(session.stack[0].panel.layout.item(1));
                let exit = match case {
                    0 => Some(Exit::Sibling(second)),
                    1 => Some(Exit::Outside),
                    2 => Some(Exit::Blur),
                    _ => None,
                };
                let cell = Cell::new(Some(&mut catalog));
                let attempt = Cell::new(0);
                let local = |page, at| {
                    attempt.set(attempt.get() + 1);
                    let catalog = cell.take().ok_or("reentry")?;
                    POINTER.set(Some((first, matches!(exit, Some(Exit::Sibling(_))))));
                    let result = track(owner, parent, child, attempt.get(), exit, || {
                        catalog.local(page, &req, &shell, at, &|| Ok(()))
                    });
                    POINTER.set(None);
                    cell.set(Some(catalog));
                    result
                };
                let mut session = session.with_local(&local);
                let start = session.pointer(0, WM_LBUTTONDOWN, first);
                if transient.is_some() {
                    ensure!(start.err().as_deref() == Some("局部原生菜单回调失效"));
                    ensure!(trace.calls.get() == 0 && trace.drawn.get() == 0);
                    ensure!(unsafe { GetMenuItemCount(Some(child)) } == 1);
                    ensure!(native_windows().is_empty());
                    drop(session);
                    drop(catalog);
                    drop(shell);
                    ensure!(
                        *trace.events.borrow()
                            == [
                                (WM_INITMENUPOPUP, root),
                                (WM_INITMENUPOPUP, child),
                                (WM_UNINITMENUPOPUP, child),
                                (WM_UNINITMENUPOPUP, root)
                            ]
                    );
                    println!("mixed: transient={transient:?} rejected before draw");
                    continue;
                }
                if let Some(exit) = exit {
                    if matches!(exit, Exit::Sibling(_)) {
                        ensure!(start? == Continue(()));
                        ensure!(session.stack[0].panel.layout.selected == Some(1));
                        for point in [first, second] {
                            ensure!(session.pointer(0, WM_LBUTTONUP, point)? == Continue(()));
                        }
                        ensure!(session.press_key(&|| true, VK_ESCAPE)? == Break(None));
                    } else {
                        ensure!(start? == Break(None));
                    }
                    drop(session);
                    drop(catalog);
                    drop(shell);
                    ensure!(trace.calls.get() == 0 && attempt.get() == 1);
                    ensure!(
                        *trace.events.borrow()
                            == [
                                (WM_INITMENUPOPUP, root),
                                (WM_INITMENUPOPUP, child),
                                (WM_UNINITMENUPOPUP, child),
                                (WM_UNINITMENUPOPUP, root)
                            ]
                    );
                    println!("mixed: synthetic pointer / private focus {exit:?} calls=0");
                    continue;
                }
                ensure!(start? == Continue(()));
                ensure!(attempt.get() == 1 && trace.calls.get() == 0);
                for point in [second, first, second] {
                    ensure!(session.pointer(0, WM_MOUSEMOVE, point)? == Continue(()));
                }
                ensure!(session.pointer(0, WM_LBUTTONUP, second)? == Continue(()));
                ensure!(attempt.get() == 1 && trace.calls.get() == 0);
                let mut events = vec![
                    (WM_INITMENUPOPUP, root),
                    (WM_INITMENUPOPUP, child),
                    (WM_UNINITMENUPOPUP, child),
                ];
                ensure!(*trace.events.borrow() == events);
                if select {
                    ensure!(session.press_key(&|| true, VK_HOME)? == Continue(()));
                    let Break(Some(token)) = session.press_key(&|| true, VK_RIGHT)? else {
                        return Err("missing selection".into());
                    };
                    drop(session);
                    let pick = catalog.finish(&shell, token)?;
                    ensure!(matches!(&pick,original::Pick::Shell(s) if s.offset == LEAF-FIRST));
                    events.extend([(WM_INITMENUPOPUP, child), (WM_UNINITMENUPOPUP, child)]);
                    let mut report = Report::default();
                    trace.accept.set(accept);
                    if revoke {
                        ensure!(
                            unsafe { EnableMenuItem(child, 0, MF_BYPOSITION | MF_GRAYED) }.0 == 0
                        );
                    }
                    let result = req.finish_session(
                        shell,
                        Some(pick),
                        crate::menu::original::CommandHost {
                            dialog_owner: owner,
                            operations: &crate::operations::Operations::new(owner, false)?,
                            arrangement: &Arrangement::default(),
                        },
                        &|| Ok(()),
                        |_, _| panic!(),
                        &mut report,
                    );
                    ensure!(result.is_ok() == (accept && !revoke));
                    ensure!(
                        trace.calls.get() == u32::from(!revoke)
                            && report.count as u32 == trace.calls.get()
                    );
                    println!(
                        "mixed: accepted={accept} revoked={revoke} calls={}",
                        trace.calls.get()
                    );
                } else {
                    ensure!(session.press_key(&|| true, VK_ESCAPE)? == Break(None));
                    drop(session);
                    drop(catalog);
                    drop(shell);
                    ensure!(trace.calls.get() == 0);
                }
                println!(
                    "mixed: init={:?} measure={} draw={}",
                    trace.positions.borrow(),
                    trace.measured.get(),
                    trace.drawn.get()
                );
                ensure!(*trace.positions.borrow() == vec![1; attempt.get()]);
                ensure!(trace.measured.get() > 0 && trace.drawn.get() > 0);
                events.push((WM_UNINITMENUPOPUP, root));
                ensure!(*trace.events.borrow() == events);
                unsafe {
                    ensure!(
                        !IsMenu(root).as_bool()
                            && !IsMenu(child).as_bool()
                            && !IsWindow(Some(parent)).as_bool()
                    );
                    ensure!(GetFocus() == owner && GetCapture().is_invalid());
                }
            }
            Ok(())
        })
    })
}
