//! A real, same-STA desktop view supplies the popup context. The surface
//! still owns message handling, selection proof and command dispatch.
use super::*;

pub(in crate::menu) const CWM_GETISHELLBROWSER: u32 = WM_USER + 7;

fn local_query(sender: u32, w: WPARAM, l: LPARAM, reply: LRESULT) -> bool {
    sender == ISMEX_NOSEND && w.0 == 0 && l.0 == 0 && reply.0 == 0
}

#[derive(Clone, Copy)]
pub(in crate::menu) enum Binding {
    Original(usize),
    Mirror(usize),
}

impl Binding {
    fn key(self) -> usize {
        match self {
            Self::Original(key) | Self::Mirror(key) => key,
        }
    }
}

fn active_surface(hwnd: HWND, key: usize) -> Option<HWND> {
    let (binding, surface) = SESSION.with_borrow(|s| {
        s.as_ref()
            .filter(|s| s.hwnd == hwnd && s.binding.key() == key)
            .map(|s| (s.binding, s.surface))
    })?;
    let active = match binding {
        Binding::Original(key) => ROUTE.with_borrow(|r| {
            r.as_ref()
                .is_some_and(|route| route.owner == surface && Rc::as_ptr(route) as usize == key)
        }),
        Binding::Mirror(key) => mirror::active(key),
    };
    (active && unsafe { IsChild(surface, hwnd) }.as_bool()).then_some(surface)
}

struct Session {
    hwnd: HWND,
    surface: HWND,
    binding: Binding,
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
                    .filter(|s| s.hwnd == hwnd && s.binding.key() == id)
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

pub(in crate::menu) struct PopupHost<'a> {
    pub(in crate::menu) surface: HWND,
    local: Option<LocalView<'a>>,
}

struct LocalView<'a> {
    view: &'a shell::view::View,
    validate: &'a dyn Fn() -> crate::failure::HostResult<()>,
}

impl Native {
    pub(in crate::menu) fn popup_host<'a>(
        &'a self,
        req: &Request<'_>,
        validate: &'a dyn Fn() -> crate::failure::HostResult<()>,
    ) -> PopupHost<'a> {
        let mut host = PopupHost::surface(req.owner);
        if req.layer
            && req.items.is_empty()
            && let Some(Desktop::Local(view)) = &self.desktop
        {
            host.local = Some(LocalView { view, validate });
        }
        host
    }
}

impl PopupHost<'_> {
    pub(in crate::menu) fn surface(surface: HWND) -> Self {
        Self {
            surface,
            local: None,
        }
    }

    pub(in crate::menu) fn track(
        self,
        binding: Binding,
        run: impl FnOnce(HWND) -> u32,
    ) -> crate::failure::HostResult<u32> {
        let Some(LocalView { view, validate }) = self.local else {
            return Ok(run(self.surface));
        };
        let trace = std::env::var_os("ICON_LAYER_MENU_TRACE").as_deref() == Some("1".as_ref());
        // A view without a browser service can still supply a valid background
        // menu. Keep the original surface route only before the first popup.
        let key = binding.key();
        let owner = view.desktop_popup_owner(self.surface)?;
        let Some((hwnd, browser)) = owner.filter(|(hwnd, _)| {
            unsafe { SetWindowSubclass(*hwnd, Some(procedure), key, trace as usize) }.as_bool()
        }) else {
            view.folder_view()?;
            validate()?;
            if trace {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "native-menu owner=surface");
            }
            return Ok(run(self.surface));
        };
        let bridge = Bridge(
            hwnd,
            key,
            SESSION.replace(Some(Session {
                hwnd,
                surface: self.surface,
                binding,
                browser,
            })),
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
        let id = run(hwnd);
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
        if id != 0 && view.desktop_popup_owner(self.surface)?.map(|v| v.0) != Some(hwnd) {
            return Err("桌面菜单视图已改变".into());
        }
        Ok(id)
    }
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
