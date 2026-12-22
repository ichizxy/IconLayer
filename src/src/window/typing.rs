//! Search only committed characters; Windows still owns IME and native EDIT.
use super::*;
use crate::model::prefix::Committed;
pub(super) use crate::model::prefix::Prefix;
use windows::Win32::UI::{
    Input::Ime::*,
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

impl Surface {
    pub(super) fn typed(&self, msg: u32, w: WPARAM) {
        let mut s = self.state.borrow_mut();
        if !s.focused || s.mouse().held() || !s.desktop.view().visible {
            return;
        }
        let input = if msg == WM_UNICHAR {
            Committed::CodePoint(w.0 as u32)
        } else {
            Committed::Utf16(w.0 as u16)
        };
        self.typing
            .borrow_mut()
            .commit(input, Instant::now(), &mut s.desktop);
    }

    pub(super) fn place_composition(&self) {
        let pt = {
            let s = self.state.borrow();
            let Some(id) = s.desktop.focus().filter(|_| s.desktop.view().visible) else {
                return;
            };
            let label = s.desktop.icon_frame(id).label;
            POINT {
                x: label.left - s.layout.bounds.left,
                y: label.top - s.layout.bounds.top,
            }
        };
        if !crate::session::isolated() {
            with_context(self.hwnd, |ctx| unsafe {
                let _ = ImmSetCompositionWindow(
                    ctx,
                    &COMPOSITIONFORM {
                        dwStyle: CFS_POINT,
                        ptCurrentPos: pt,
                        ..Default::default()
                    },
                );
            });
        }
    }
}

fn with_context(hwnd: HWND, f: impl FnOnce(HIMC)) {
    unsafe {
        let ctx = ImmGetContext(hwnd);
        if !ctx.is_invalid() {
            f(ctx);
            let _ = ImmReleaseContext(hwnd, ctx);
        }
    }
}

#[derive(Default)]
pub(super) struct Composition {
    started: Cell<bool>,
    candidates: Cell<u32>,
}

impl Composition {
    pub(super) fn notice(&self, msg: u32, w: WPARAM, l: LPARAM) {
        match msg {
            WM_IME_STARTCOMPOSITION => self.started.set(true),
            WM_IME_ENDCOMPOSITION => self.started.set(false),
            // IMN_OPEN/CLOSECANDIDATE carry a bit per candidate list.
            // A list can remain open after the composition itself ends.
            WM_IME_NOTIFY if w.0 as u32 == IMN_OPENCANDIDATE => {
                self.candidates.set(self.candidates.get() | l.0 as u32);
            }
            WM_IME_NOTIFY if w.0 as u32 == IMN_CLOSECANDIDATE => {
                self.candidates.set(self.candidates.get() & !(l.0 as u32));
            }
            WM_KILLFOCUS | WM_CANCELMODE => {
                self.started.set(false);
                self.candidates.set(0);
            }
            _ => {}
        }
    }

    pub(super) fn active(&self) -> bool {
        self.started.get() || self.candidates.get() != 0
    }

    // Usually the IME consumes these keys before dispatch. If it forwards a
    // key while composing, that key still belongs to the candidate.
    pub(super) fn confirm_or_cancel(&self, hwnd: HWND, key: VIRTUAL_KEY) -> bool {
        if !matches!(key, VK_RETURN | VK_ESCAPE) {
            return false;
        }
        let mut handled = self.active();
        if !crate::session::isolated() {
            with_context(hwnd, |ctx| unsafe {
                handled |= ImmGetCompositionStringW(ctx, GCS_COMPSTR, None, 0) > 0;
                if handled {
                    let index = if key == VK_ESCAPE {
                        CPS_CANCEL
                    } else {
                        CPS_COMPLETE
                    };
                    let _ = ImmNotifyIME(ctx, NI_COMPOSITIONSTR, index, 0);
                }
            });
        }
        handled
    }
}

// IMM sends synchronous notices too, not just messages seen by the
// editor's nested pump. Observe both on the actual EDIT.
pub(super) struct EditComposition {
    hwnd: HWND,
    pub state: Box<Composition>,
}

impl EditComposition {
    pub fn attach(hwnd: HWND) -> AppResult<Self> {
        let state = Box::<Composition>::default();
        unsafe {
            SetWindowSubclass(
                hwnd,
                Some(edit_proc),
                1,
                (&*state as *const Composition) as usize,
            )
            .ok()
            .map_err(error)?;
        }
        Ok(Self { hwnd, state })
    }
}

impl Drop for EditComposition {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.hwnd, Some(edit_proc), 1);
        }
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    context: usize,
) -> LRESULT {
    // Box lives until the subclass is removed on this STA.
    unsafe {
        (*(context as *const Composition)).notice(msg, w, l);
        DefSubclassProc(hwnd, msg, w, l)
    }
}

#[test]
fn committed_messages_respect_focus_and_clear_partial_pairs_on_blur() -> AppResult<()> {
    use crate::check;
    check::menus::process::private_test(|| {
        let dir = crate::fixture::fresh_dir("typing")?;
        let mut items = Vec::new();
        for name in ["甲.txt", "🚲车.txt"] {
            let file = dir.join(name);
            std::fs::write(&file, b"").map_err(|e| e.to_string())?;
            items.push(Item {
                source: file.into(),
                name: name.into(),
            });
        }
        let app = Window::new(items, false)?;
        let send = |msg, w| check::send_owned(app.hwnd, msg, w, 1);
        let focus = || app.state.borrow().desktop.focus();
        let mut pair = [0; 2];
        '🚲'.encode_utf16(&mut pair);
        let [high, low] = pair.map(usize::from);
        send(WM_SETFOCUS, 0);
        send(WM_IME_CHAR, '甲' as usize);
        assert_eq!(focus(), Some(0));
        send(WM_CHAR, high);
        send(WM_KILLFOCUS, 0);
        send(WM_UNICHAR, '🚲' as usize);
        assert_eq!(focus(), Some(0));
        send(WM_SETFOCUS, 0);
        send(WM_CHAR, low);
        assert_eq!(focus(), Some(0));
        send(WM_CHAR, high);
        send(WM_CHAR, low);
        assert_eq!(focus(), Some(1));
        send(WM_CHAR, '甲' as usize);
        assert_eq!(focus(), Some(0));
        send(WM_UNICHAR, '🚲' as usize);
        assert_eq!(focus(), Some(1));
        app.check_error()
    })
}

#[test]
fn lists_and_composition_are_independent_until_focus_or_mode_changes() {
    let state = Composition::default();
    let notify = |kind: u32, bits| state.notice(WM_IME_NOTIFY, WPARAM(kind as usize), LPARAM(bits));
    let send = |msg| state.notice(msg, WPARAM(0), LPARAM(0));
    for reset in [WM_CANCELMODE, WM_KILLFOCUS] {
        send(WM_IME_STARTCOMPOSITION);
        notify(IMN_OPENCANDIDATE, 1);
        notify(IMN_OPENCANDIDATE, 2);
        notify(IMN_CLOSECANDIDATE, 2);
        send(WM_IME_ENDCOMPOSITION);
        assert!(state.active());
        notify(IMN_CLOSECANDIDATE, 1);
        assert!(!state.active());
        send(WM_IME_STARTCOMPOSITION);
        notify(IMN_OPENCANDIDATE, 3);
        notify(IMN_CLOSECANDIDATE, 3);
        assert!(state.active());
        notify(IMN_OPENCANDIDATE, 1);
        send(reset);
        assert!(!state.active());
    }
}
