//! Exercise the actual layered Window in the same synthetic hierarchy. Only
//! the verified non-input recovery worker can make this fixture visible.
use super::*;
use crate::{check::send_owned, screens::Layout, snapshot::Bound, window::Window as Surface};
use std::{cell::Cell, fs};
use windows::Win32::{
    System::{Ole::RevokeDragDrop, Threading::GetCurrentThreadId},
    UI::Input::KeyboardAndMouse::{GetCapture, GetFocus, VK_ESCAPE, VK_HOME},
};

thread_local! {
    static MENU: Cell<Option<HWND>> = const { Cell::new(None) };
    static SAW_MENU: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn interrupt_menu(owner: HWND, _: u32, _: usize, _: u32) {
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetGUIThreadInfo(GetCurrentThreadId(), &mut gui).is_ok()
            && gui.flags.contains(GUI_INMENUMODE)
            && gui.hwndMenuOwner == owner
            && let Some(native) = MENU.take()
        {
            SAW_MENU.set(true);
            let _ = ShowWindow(native, SW_SHOWNOACTIVATE);
        }
    }
}

fn menu(surface: &Surface, at: POINT, native: HWND) -> AppResult<()> {
    MENU.set(Some(native));
    let timer = unsafe { SetTimer(Some(surface.hwnd), 17, 30, Some(interrupt_menu)) };
    require!(timer != 0);
    let result = surface.check_modal_recovery(at);
    unsafe { KillTimer(Some(surface.hwnd), timer) }.map_err(error)?;
    result?;
    require!(SAW_MENU.take() && MENU.take().is_none());
    Ok(())
}

fn place(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) -> AppResult<()> {
    unsafe { SetWindowPos(hwnd, Some(HWND_TOP), x, y, w, h, SWP_SHOWWINDOW) }.map_err(error)
}

unsafe extern "system" fn close_timeout(_: HWND, _: u32, _: usize, _: u32) {
    unsafe { PostQuitMessage(ERROR_TIMEOUT.0 as i32) };
}

pub(super) fn run() -> AppResult<()> {
    require!(crate::session::isolated());
    let dir = crate::fixture::fresh_dir("sync-recovery")?;
    let _lease = Bound::directory(&dir)?.lock_directory()?;
    let a = dir.join("a");
    let b = dir.join("b");
    for folder in [&a, &b] {
        fs::create_dir(folder).map_err(|_| "无法创建恢复夹具")?;
    }
    let sample = a.join("恢复.txt");
    fs::write(&sample, b"recovery").map_err(|_| "无法写入恢复夹具")?;
    let stamp = crate::snapshot::stamp(sample.as_os_str()).ok_or("样本身份不可用")?;
    let root = window(ROOT, None)?;
    let view = window(VIEW, Some(root.0))?;
    let native = window(LIST, Some(view.0))?;
    let scope = Scope::Mounted(id());
    let bounds = Layout::physical()?.bounds;
    let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    place(root.0, bounds.left, bounds.top, w, h)?;
    place(native.0, 0, 0, w, h)?;
    place(view.0, 0, 0, w, h)?;
    let host = Host::find(scope)?;
    let clean = || host.clean() && host.unclaimed() && Signals::open(scope).is_err();
    require!(clean());
    {
        // First frame succeeded as a popup, but the mounted frame doesn't
        // fit the simulated host. The original list must never be hidden.
        let surface = Surface::check_layer(&a, &b)?;
        let reason = Session::start_with(scope, surface.hwnd, reveal, |_| {
            place(view.0, 0, 0, 64, 64)?;
            surface.prepare_mounted_frame(view.0)
        })
        .err()
        .ok_or("工作区裁切未拒绝")?;
        let message = reason.to_string();
        require!(
            matches!(reason, Stop::Unconfirmed { cause: Some(_), .. })
                && message.contains("首帧")
                && message.contains("未能确认原图标层恢复")
                && !host.clean()
                && host.unclaimed()
                && visible(native.0)
                && !visible(surface.hwnd)
        );
        println!(
            r#"{{"case":"clipped_mounted_frame","expected":"refuse","native":true,"layer":false,"status":"pass"}}"#
        );
    }
    place(view.0, 0, 0, w, h)?;
    require!(clean());
    let mut safe = true;
    for (case, clipped) in [
        ("clipped_root_start", root.0),
        ("clipped_native_start", native.0),
    ] {
        let surface = Surface::check_layer(&a, &b)?;
        unsafe { SetWindowPos(clipped, None, 0, 0, 64, 64, SWP_NOMOVE | SWP_NOZORDER) }
            .map_err(error)?;
        let attempt = Session::attach_in(scope, &surface);
        let denied = attempt.is_err() && visible(native.0) && !visible(surface.hwnd);
        println!(r#"{{"case":"{case}","expected_refusal":true,"actual_refusal":{denied}}}"#);
        safe &= denied;
        drop(attempt);
        unsafe { SetWindowPos(clipped, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER) }
            .map_err(error)?;
        require!(clean());
    }
    {
        let surface = Surface::check_layer(&a, &b)?;
        let session = Session::attach_in(scope, &surface)?;
        place(root.0, bounds.left, bounds.top, 64, 64)?;
        let interrupted = session.check().is_err();
        let unconfirmed = session.shutdown().is_err();
        drop(session);
        let retry_refused = guard::request_restore(scope).is_err();
        let mut rect = RECT::default();
        unsafe { GetClientRect(root.0, &mut rect) }.map_err(error)?;
        require!(
            (rect.right, rect.bottom) == (64, 64) && visible(native.0) && !visible(surface.hwnd)
        );
        println!(
            r#"{{"case":"clipped_root_active","interrupted":{interrupted},"unconfirmed":{unconfirmed},"retry_refused":{retry_refused},"native_shown":true,"geometry_preserved":true}}"#
        );
        safe &= interrupted && unconfirmed && retry_refused;
        place(root.0, bounds.left, bounds.top, w, h)?;
        require!(clean());
    }
    for case in [
        "focused_esc",
        "display_retry",
        "nonzero_quit",
        "capture_loss",
        "invalid_popup",
        "menu_loss",
        "ole_loss",
        "ole_release_first",
    ] {
        let surface = Surface::check_layer(&a, &b)?;
        let hwnd = surface.hwnd;
        let icon = surface.state.borrow().desktop.frames()[0].icon;
        let at = POINT {
            x: (icon.left + icon.right) / 2,
            y: (icon.top + icon.bottom) / 2,
        };
        let blank = POINT {
            x: bounds.right - 20,
            y: bounds.bottom - 20,
        };
        let hit = |p| unsafe { WindowFromPoint(p) };
        require!(clean() && hit(at) == native.0 && hit(blank) == native.0);
        let session = Session::attach_in(scope, &surface)?;
        require!(!visible(native.0) && hit(at) == hwnd && hit(blank) == hwnd);
        require!(session.binding.armed() && session.binding.intact());
        let pos =
            ((at.x - bounds.left) as u16 as u32) | (((at.y - bounds.top) as u16 as u32) << 16);
        let mut exercised = false;
        let mut deadline = 0;
        let result = surface.run_session_with(Some(session), || -> AppResult<()> {
            send_owned(hwnd, WM_LBUTTONDOWN, 1, pos as isize);
            require!(unsafe { GetFocus() } == hwnd && unsafe { GetCapture() } == hwnd);
            require!(surface.state.borrow().desktop.selection().eq([0]));
            if !matches!(case, "capture_loss" | "display_retry") {
                send_owned(hwnd, WM_KEYDOWN, VK_ESCAPE.0.into(), 1);
                require!(unsafe { GetCapture() }.is_invalid());
                let mut pending = MSG::default();
                require!(
                    !unsafe { PeekMessageW(&mut pending, None, WM_QUIT, WM_QUIT, PM_NOREMOVE) }
                        .as_bool()
                );
            }
            match case {
                "display_retry" => {
                    use crate::ole::Host as _;
                    let current = Layout::physical()?;
                    let owner = surface.state.borrow().session.as_ref().and_then(|s| s.upgrade())
                        .ok_or("隔离会话已失效")?;
                    // No real display settings are changed. Simulate a failed
                    // read while captured; drive the actual owner and guard
                    // with the forwarded display event and child DPI message.
                    require!(matches!(owner.display.observe(
                        owner.binding, &current, None, false, std::time::Instant::now()
                    )?, display::Frame::Wait));
                    require!(owner.check().is_err() && !surface.state.can_commit());
                    send_owned(hwnd, WM_DISPLAYCHANGE, 0, 0);
                    require!(unsafe { GetCapture() }.is_invalid());
                    require!(owner.check().is_ok() && surface.state.can_commit());
                    let mut previous = current.clone();
                    previous.monitors[0].dpi += 48;
                    surface.state.borrow_mut().resize(previous)?;
                    send_owned(hwnd, WM_DPICHANGED_AFTERPARENT, 0, 0);
                    require!(owner.check().is_ok() && surface.state.can_commit());
                    require!(owner.binding.aligned(&current) && !visible(native.0));
                    send_owned(hwnd, WM_LBUTTONDOWN, 1, pos as isize);
                    require!(unsafe { GetCapture() } == hwnd);
                    send_owned(hwnd, WM_KEYDOWN, VK_ESCAPE.0.into(), 1);
                    require!(unsafe { GetCapture() }.is_invalid());
                    println!(r#"{{"case":"display_retry","stale_input":false,"capture_resumed":true,"native_hidden":true}}"#);
                    deadline = unsafe { SetTimer(Some(hwnd), 18, 3000, Some(close_timeout)) };
                    require!(deadline != 0);
                    send_owned(hwnd, WM_CLOSE, 0, 0);
                }
                "focused_esc" => {
                    // The first Escape released capture. A fresh Escape
                    // clears selection; another, on empty space, is inert.
                    require!(surface.state.borrow().desktop.selection().eq([0]));
                    let quit_pending = || {
                        let mut pending = MSG::default();
                        unsafe { PeekMessageW(&mut pending, None, WM_QUIT, WM_QUIT, PM_NOREMOVE) }
                            .as_bool()
                    };
                    for _ in 0..2 {
                        send_owned(hwnd, WM_KEYDOWN, VK_ESCAPE.0.into(), 1);
                        require!(surface.state.borrow().desktop.selection().next().is_none());
                        require!(!quit_pending() && unsafe { GetFocus() } == hwnd);
                        require!(!visible(native.0) && hit(at) == hwnd && hit(blank) == hwnd);
                    }
                    send_owned(hwnd, WM_KEYDOWN, VK_HOME.0.into(), 1);
                    require!(surface.state.borrow().desktop.selection().eq([0]));
                    // PostQuitMessage can be deferred behind queued work.
                    // Let the normal pump receive it. A missed close must
                    // fail the fixture instead of waiting for user input.
                    deadline = unsafe { SetTimer(Some(hwnd), 18, 3000, Some(close_timeout)) };
                    require!(deadline != 0);
                    send_owned(hwnd, WM_CLOSE, 0, 0);
                    println!(
                        r#"{{"case":"focused_esc","cleared":true,"idle_alive":true,"home_selected":true,"close":"WM_CLOSE"}}"#
                    );
                }
                "nonzero_quit" => unsafe { PostQuitMessage(17) },
                "capture_loss" => unsafe {
                    let _ = ShowWindow(native.0, SW_SHOWNOACTIVATE);
                },
                "invalid_popup" => {
                    unsafe {
                        let _ = ShowWindow(native.0, SW_SHOWNOACTIVATE);
                    }
                    PARENT_MENU.set(0);
                    send_owned(hwnd, WM_CONTEXTMENU, hwnd.0 as usize, -1);
                    let count = PARENT_MENU.take();
                    println!(r#"{{"case":"invalid_popup_parent","expected":0,"actual":{count}}}"#);
                    safe &= count == 0;
                }
                "menu_loss" => menu(&surface, at, native.0)?,
                "ole_loss" | "ole_release_first" => surface.controller.check_recovery_drag(
                    sample.clone().into(),
                    native.0,
                    case == "ole_loss",
                )?,
                _ => unreachable!(),
            }
            exercised = true;
            Ok(())
        }).map_err(String::from);
        if deadline != 0 {
            unsafe { KillTimer(Some(hwnd), deadline) }.map_err(error)?;
        }
        let expected_ok = matches!(case, "focused_esc" | "display_retry");
        println!(
            r#"{{"case":"{case}","exercised":{exercised},"expected_ok":{expected_ok},"actual_ok":{},"native_visible":{},"layer_visible":{},"capture_released":{}}}"#,
            result.is_ok(),
            visible(native.0),
            visible(hwnd),
            unsafe { GetCapture() }.is_invalid()
        );
        if !exercised {
            return result.and(Err("未注入预期故障".into()));
        }
        require!(result.is_ok() == expected_ok);
        if case == "nonzero_quit" {
            require!(result.is_err_and(|s| s.ends_with("17")));
        } else if !expected_ok {
            require!(result.is_err_and(|s| s.contains("宿主/恢复进程发生变化")));
        }
        require!(clean() && !visible(hwnd) && marker(hwnd, scope) == 0);
        require!(unsafe { GetCapture() }.is_invalid() && !surface.controller.active());
        require!(
            unsafe { RevokeDragDrop(hwnd) }.is_err_and(|e| e.code() == DRAGDROP_E_NOTREGISTERED)
        );
        require!(hit(at) == native.0 && hit(blank) == native.0);
        drop(surface);
        require!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        require!(find_child(host.view, scope.layer()).is_none());
        require!(fs::read_dir(&a).is_ok_and(|items| items.count() == 1));
        require!(fs::read_dir(&b).is_ok_and(|items| items.count() == 0));
        require!(crate::snapshot::stamp(sample.as_os_str()) == Some(stamp));
        require!(fs::read(&sample).is_ok_and(|v| v == b"recovery"));
        println!(
            r#"{{"case":"{case}","scope":"private_mounted_surface","hit":"native>layer>native","focused":true,"captured":true,"ole_revoked":true,"marks":0,"files_unchanged":true,"status":"pass"}}"#
        );
    }
    require!(safe);
    Ok(())
}
