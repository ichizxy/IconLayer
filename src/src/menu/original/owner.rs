//! A real, same-STA desktop view supplies the popup context. The surface
//! still owns message handling, selection proof and command dispatch.
use super::*;

const CWM_GETISHELLBROWSER: u32 = WM_USER + 7;

fn local_query(sender: u32, w: WPARAM, l: LPARAM, reply: LRESULT) -> bool {
    sender == ISMEX_NOSEND && w.0 == 0 && l.0 == 0 && reply.0 == 0
}

fn active_surface(hwnd: HWND, key: usize) -> Option<HWND> {
    let route = ROUTE.with_borrow(Clone::clone)?;
    (Rc::as_ptr(&route) as usize == key && unsafe { IsChild(route.owner, hwnd) }.as_bool())
        .then_some(route.owner)
}

struct Session {
    hwnd: HWND,
    key: usize,
    browser: IShellBrowser,
}
thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

struct Bridge(HWND, usize, Option<Session>);

impl Drop for Bridge {
    fn drop(&mut self) {
        let current = SESSION.replace(self.2.take());
        unsafe {
            let _ = RemoveWindowSubclass(self.0, Some(procedure), self.1);
        }
        drop(current);
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    trace: usize,
) -> LRESULT {
    let sender = unsafe { InSendMessageEx(None) };
    if msg == CWM_GETISHELLBROWSER {
        use std::io::Write;
        let local = sender == ISMEX_NOSEND;
        let reply = unsafe { DefSubclassProc(hwnd, msg, w, l) };
        // Borrow only for a synchronous local query. No COM reference is
        // reconstructed from a window message or transferred to the caller.
        let borrowed = if local_query(sender, w, l, reply) && active_surface(hwnd, id).is_some() {
            SESSION.with_borrow(|s| {
                s.as_ref()
                    .filter(|s| s.hwnd == hwnd && s.key == id)
                    .map(|s| LRESULT(s.browser.as_raw() as isize))
            })
        } else {
            None
        };
        if trace != 0 {
            let _ = writeln!(
                std::io::stderr(),
                "native-menu view-browser-query local={local} nonzero={} borrowed={}",
                reply.0 != 0,
                borrowed.is_some()
            );
        }
        return borrowed.unwrap_or(reply);
    }
    let menu_message = match msg {
        WM_INITMENUPOPUP | WM_UNINITMENUPOPUP | WM_MENUSELECT | WM_MENUCHAR => true,
        WM_DRAWITEM | WM_MEASUREITEM => w.0 == 0,
        _ => false,
    };
    if menu_message
        && sender == ISMEX_NOSEND
        && let Some(surface) = active_surface(hwnd, id)
    {
        return unsafe { SendMessageW(surface, msg, Some(w), Some(l)) };
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

pub(super) fn track(
    native: &Native,
    req: &Request<'_>,
    route: &Rc<Routing>,
    validate: &dyn Fn() -> AppResult<()>,
) -> AppResult<u32> {
    let root = native.popup.0;
    let Some(Desktop::Local(view)) = &native.desktop else {
        return Ok(route.track(root, req.at));
    };
    if !req.layer || !req.items.is_empty() {
        return Ok(route.track(root, req.at));
    }
    let trace = std::env::var_os("ICON_LAYER_MENU_TRACE").as_deref() == Some("1".as_ref());
    // A view without a browser service can still supply a valid background
    // menu. Keep the original surface route only before the first popup.
    let surface = || {
        native.verify_desktop()?;
        validate()?;
        if trace {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "native-menu owner=surface");
        }
        Ok(route.track(root, req.at))
    };
    let Some((hwnd, browser)) = view.desktop_popup_owner(req.owner)? else {
        return surface();
    };
    let key = Rc::as_ptr(route) as usize;
    if !unsafe { SetWindowSubclass(hwnd, Some(procedure), key, trace as usize) }.as_bool() {
        return surface();
    }
    let bridge = Bridge(
        hwnd,
        key,
        SESSION.replace(Some(Session { hwnd, key, browser })),
    );
    validate()?;
    let focus = unsafe { GetFocus() };
    if trace {
        use std::io::Write;
        let mut class = [0u16; 128];
        let n = unsafe { GetClassNameW(hwnd, &mut class) };
        let _ = writeln!(
            std::io::stderr(),
            "native-menu owner=local-view class={}",
            String::from_utf16_lossy(&class[..n as usize])
        );
    }
    let id = route.track_at(root, req.at, hwnd);
    drop(bridge);
    if trace {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "native-menu local-view focus_same={} capture_free={}",
            unsafe { GetFocus() } == focus,
            unsafe { GetCapture() }.is_invalid()
        );
    }
    if id != 0 && view.desktop_popup_owner(req.owner)?.map(|v| v.0) != Some(hwnd) {
        return Err("桌面菜单视图已改变".into());
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_query_requires_unanswered_local_request() {
        let allowed =
            |sender, w, l, reply| local_query(sender, WPARAM(w), LPARAM(l), LRESULT(reply));
        assert!(allowed(ISMEX_NOSEND, 0, 0, 0));
        for sender in [
            ISMEX_SEND,
            ISMEX_NOTIFY,
            ISMEX_CALLBACK,
            ISMEX_SEND | ISMEX_REPLIED,
        ] {
            assert!(!allowed(sender, 0, 0, 0));
        }
        assert!(!allowed(ISMEX_NOSEND, 1, 0, 0));
        assert!(!allowed(ISMEX_NOSEND, 0, -1, 0));
        assert!(!allowed(ISMEX_NOSEND, 0, 0, 1));
    }
}
