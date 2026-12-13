//! Search only committed characters; Windows still owns IME and native EDIT.
use super::*;
use windows::Win32::UI::{
    Input::Ime::*,
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

#[derive(Default)]
pub(super) struct Prefix {
    high: Option<u16>,
    text: String,
    last: Option<Instant>,
}

impl Prefix {
    fn decode(&mut self, unit: u16) -> Option<char> {
        let high = self.high.take();
        if (0xd800..=0xdbff).contains(&unit) {
            self.high = Some(unit);
            return None;
        }
        if (0xdc00..=0xdfff).contains(&unit) {
            return char::decode_utf16([high?, unit]).next()?.ok();
        }
        char::from_u32(unit as u32)
    }

    fn push(&mut self, c: char, now: Instant, desktop: &mut Desktop) {
        // Space selects on key-down. A translated shortcut or CR must
        // never turn into a second action.
        if c.is_control() || c == ' ' {
            return;
        }
        let incoming = c.to_lowercase().collect::<String>();
        let fresh = self
            .last
            .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1));
        self.last = Some(now);
        if fresh || self.text == incoming {
            self.text.clear();
        }
        let cycle = self.text.is_empty();
        self.text.push_str(&incoming);
        if !desktop.find_prefix(&self.text, cycle) && !cycle {
            self.text = incoming;
            desktop.find_prefix(&self.text, true);
        }
    }
}

impl Surface {
    pub(super) fn typed(&self, msg: u32, w: WPARAM) {
        let mut s = self.state.borrow_mut();
        if !s.focused || s.press.is_some() || !s.desktop.view().visible {
            return;
        }
        let mut prefix = self.typing.borrow_mut();
        let c = if msg == WM_UNICHAR {
            prefix.high = None;
            char::from_u32(w.0 as u32)
        } else {
            prefix.decode(w.0 as u16)
        };
        if let Some(c) = c {
            prefix.push(c, Instant::now(), &mut s.desktop);
        }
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
        if !crate::check::isolated() {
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

#[test]
fn committed_prefix_resets_after_a_pause_and_ignores_confirmation() {
    let mut prefix = Prefix::default();
    let mut desktop = Desktop::default();
    let now = Instant::now();
    prefix.push('A', now, &mut desktop);
    assert_eq!(prefix.text, "a");
    prefix.push('\r', now + Duration::from_millis(950), &mut desktop);
    assert_eq!(prefix.last, Some(now));
    prefix.push('文', now + Duration::from_secs(1), &mut desktop);
    assert_eq!(prefix.text, "文");
    assert_eq!(prefix.decode(0xd800), None);
    assert_eq!(prefix.decode('a' as u16), Some('a'));
    assert_eq!(prefix.decode(0xdc00), None);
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
        if !crate::check::isolated() {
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
