//! Ask the real desktop view to own its background popup. No menu verbs or
//! Explorer windows other than the bound desktop view are controlled here.
use crate::Result;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    UI::WindowsAndMessaging::*,
};

pub(crate) const COMPLETED: u32 = WM_APP + 82;
const HANDOFF_LIMIT: Duration = Duration::from_secs(120);
const SETTLE_LIMIT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy)]
enum Phase {
    Sent(Instant),
    Returned(Instant),
    Expired,
}

#[derive(Clone, Copy)]
struct Request {
    controller: HWND,
    view: HWND,
    token: usize,
    phase: Phase,
}

thread_local! {
    // The async callback runs on the same thread as the sender. It receives a
    // scalar token, never an address whose owner might already have exited.
    static REQUEST: Cell<Option<Request>> = const { Cell::new(None) };
    static NEXT_TOKEN: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn pending_token() -> Option<usize> {
    REQUEST.with(|slot| slot.get().map(|r| r.token))
}

pub(crate) struct ExplorerBackground {
    controller: HWND,
    view: HWND,
    icons: HWND,
    pid: u32,
    thread: u32,
}

pub(crate) fn forward_zoom(list: HWND, keys: WPARAM, point: LPARAM) -> Result<()> {
    let sent = unsafe {
        SendMessageTimeoutW(
            list,
            WM_MOUSEWHEEL,
            keys,
            point,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            500,
            None,
        )
    };
    if sent.0 == 0 {
        return Err("Explorer 未响应桌面缩放".into());
    }
    Ok(())
}

fn owner(window: HWND) -> (u32, u32) {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    (pid, thread)
}

fn class_is(window: HWND, expected: &str) -> bool {
    let mut name = [0; 32];
    let len = unsafe { GetClassNameW(window, &mut name) }.max(0) as usize;
    name[..len].iter().copied().eq(expected.encode_utf16())
}

impl ExplorerBackground {
    pub(crate) fn new(controller: HWND, view: HWND, icons: HWND) -> Self {
        let (pid, thread) = owner(view);
        Self {
            controller,
            view,
            icons,
            pid,
            thread,
        }
    }

    fn current(&self) -> bool {
        self.pid != 0
            && self.thread != 0
            && self.pid != std::process::id()
            && owner(self.controller).0 == std::process::id()
            && owner(self.view) == (self.pid, self.thread)
            && owner(self.icons) == (self.pid, self.thread)
            && owner(unsafe { GetShellWindow() }).0 == self.pid
            && class_is(self.view, "SHELLDLL_DefView")
            && class_is(self.icons, "SysListView32")
            && unsafe { GetParent(self.icons) }.ok() == Some(self.view)
            && unsafe {
                IsWindowVisible(self.view).as_bool() && !IsWindowVisible(self.icons).as_bool()
            }
    }

    fn explorer_menu_active(&self) -> Result<bool> {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe { GetGUIThreadInfo(self.thread, &mut info)? };
        Ok(!info.hwndMenuOwner.is_invalid())
    }

    /// Let the actual desktop consume the original wheel delta (including high
    /// resolution partial notches), modifiers and screen coordinates.
    pub(crate) fn zoom(&self, keys: WPARAM, point: LPARAM) -> Result<()> {
        if !self.current() {
            return Err("原生桌面视图已变更".into());
        }
        forward_zoom(self.icons, keys, point)
    }

    pub(crate) fn show(&self, point: POINT) -> Result<()> {
        if !self.current() {
            return Err("原生桌面视图已变更，无法打开背景菜单".into());
        }
        let point = packed_point(point).ok_or("原生菜单坐标超出支持范围")?;
        if REQUEST.with(|slot| slot.get().is_some()) || self.explorer_menu_active()? {
            return Ok(());
        }
        let token = NEXT_TOKEN.with(|next| {
            let token = next.get().wrapping_add(1).max(1);
            next.set(token);
            token
        });
        REQUEST.with(|slot| {
            slot.set(Some(Request {
                controller: self.controller,
                view: self.view,
                token,
                phase: Phase::Sent(Instant::now()),
            }))
        });
        // A DefView owns and runs its menu on Explorer's GUI thread; its
        // WM_CONTEXTMENU handler returns after the normal menu interaction.
        // The application neither owns the popup nor invokes a chosen verb.
        let sent = unsafe {
            SendMessageCallbackW(
                self.view,
                WM_CONTEXTMENU,
                WPARAM(self.icons.0 as usize),
                point,
                Some(returned),
                token,
            )
        };
        if let Err(error) = sent {
            self.clear();
            return Err(error.into());
        }
        Ok(())
    }

    // On the completion message or the existing health-check timer. The latter
    // also covers a failed internal notification, or a provider still unwinding
    // menu mode when its handler returns. There is no extra polling timer.
    pub(crate) fn take_refresh(&self) -> bool {
        REQUEST.with(|slot| {
            let Some(request) = slot.get().filter(|r| r.controller == self.controller) else {
                return false;
            };
            if !self.current() {
                slot.set(None);
                return false;
            }
            match request.phase {
                Phase::Sent(start) if start.elapsed() >= HANDOFF_LIMIT => {
                    // A send cannot be revoked. Keep its token until it returns
                    // or this session exits, so a hung view cannot queue a
                    // second popup. This never blocks our message loop.
                    slot.set(Some(Request {
                        phase: Phase::Expired,
                        ..request
                    }));
                    false
                }
                Phase::Returned(start) => {
                    if self.explorer_menu_active().is_ok_and(|active| !active) {
                        slot.set(None);
                        true
                    } else {
                        if start.elapsed() >= SETTLE_LIMIT {
                            slot.set(None);
                        }
                        false
                    }
                }
                _ => false,
            }
        })
    }

    pub(crate) fn holding_catalogue(&self) -> bool {
        REQUEST.with(|slot| {
            slot.get().is_some_and(|request| {
                request.controller == self.controller && !matches!(request.phase, Phase::Expired)
            })
        })
    }

    fn clear(&self) {
        REQUEST.with(|slot| {
            if slot.get().is_some_and(|r| r.controller == self.controller) {
                slot.set(None);
            }
        });
    }
}

impl Drop for ExplorerBackground {
    fn drop(&mut self) {
        self.clear();
    }
}

fn packed_point(point: POINT) -> Option<LPARAM> {
    let x = i16::try_from(point.x).ok()?;
    let y = i16::try_from(point.y).ok()?;
    // (-1,-1) is a keyboard sentinel instructing Explorer to pick its own
    // selection. Our keyboard and mouse paths both supply an actual anchor.
    if (x, y) == (-1, -1) {
        return None;
    }
    Some(LPARAM(
        usize::from(x as u16) as isize | ((y as u16 as usize) << 16) as isize,
    ))
}

unsafe extern "system" fn returned(view: HWND, message: u32, token: usize, _: LRESULT) {
    if message != WM_CONTEXTMENU {
        return;
    }
    REQUEST.with(|slot| {
        let Some(request) = slot.get().filter(|r| r.token == token && r.view == view) else {
            return;
        };
        if matches!(request.phase, Phase::Expired) {
            slot.set(None);
        } else {
            slot.set(Some(Request {
                phase: Phase::Returned(Instant::now()),
                ..request
            }));
            let _ =
                unsafe { PostMessageW(Some(request.controller), COMPLETED, WPARAM(0), LPARAM(0)) };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_anchor_preserves_signed_monitor_coordinates() {
        for (x, y) in [
            (2080, 395),
            (-1440, -200),
            (0, 0),
            (-1, 123),
            (32767, -32768),
        ] {
            let packed = packed_point(POINT { x, y }).unwrap().0;
            assert_eq!(packed as i16 as i32, x);
            assert_eq!((packed >> 16) as i16 as i32, y);
        }
        for (x, y) in [(-1, -1), (32768, 0), (0, -32769)] {
            assert!(packed_point(POINT { x, y }).is_none());
        }
    }

    #[test]
    fn late_and_foreign_completions_cannot_complete_a_new_request() {
        let controller = HWND(123isize as _);
        let view = HWND(234isize as _);
        let request = Request {
            controller,
            view,
            token: 7,
            phase: Phase::Sent(Instant::now()),
        };
        REQUEST.with(|slot| slot.set(Some(request)));
        unsafe {
            returned(view, WM_CONTEXTMENU, 6, LRESULT(0));
            returned(HWND(235isize as _), WM_CONTEXTMENU, 7, LRESULT(0));
        }
        REQUEST.with(|slot| {
            assert!(matches!(slot.get().unwrap().phase, Phase::Sent(_)));
            slot.set(Some(Request {
                phase: Phase::Expired,
                ..request
            }));
        });
        unsafe { returned(view, WM_CONTEXTMENU, 7, LRESULT(0)) };
        assert!(REQUEST.with(|slot| slot.get().is_none()));
    }
}
