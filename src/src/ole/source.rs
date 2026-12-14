use super::{Controller, Registration, data, files::Sources, image};
use crate::{AppResult, model::Point, shell};
use std::{
    ffi::OsString,
    rc::{Rc, Weak},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ClientToScreen,
        System::{Com::IDataObject, Ole::*, SystemServices::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{BOOL, HRESULT, IUnknown, Interface, implement},
};

// Mouse messages and MK_* are already logical. Only GetAsyncKeyState
// expects the physical button, including after Shell data binding.
pub(crate) fn physical_button(right: bool, swapped: bool) -> VIRTUAL_KEY {
    if right ^ swapped {
        VK_RBUTTON
    } else {
        VK_LBUTTON
    }
}

pub(super) struct Outgoing {
    pub identity: IUnknown,
    pub sources: Rc<Sources>,
    pub right: bool,
    pub epoch: u64,
    pub finished_here: std::cell::Cell<bool>,
}

struct Active(Rc<Registration>);

impl Drop for Active {
    fn drop(&mut self) {
        if self.0.source.borrow().is_some() {
            self.0.cancel();
        }
        drop(self.0.source.take());
        self.0.starting.set(false);
    }
}

pub(super) struct Drag {
    pub data: IDataObject,
    pub source: IDropSource,
    pub allowed: DROPEFFECT,
    _active: Active,
}

// A blocked gesture is never eligible for delivery. Its original UP is
// just an expiration marker for cancellation, not a new drop coordinate.
fn pending_up(hwnd: HWND, up: u32) -> Option<MSG> {
    let mut msg = MSG::default();
    let flags = PM_NOREMOVE | PM_QS_INPUT | PM_QS_POSTMESSAGE;
    (unsafe { PeekMessageW(&mut msg, Some(hwnd), up, up, flags) }.as_bool()
        && msg.hwnd == hwnd
        && msg.message == up)
        .then_some(msg)
}

// When the button went up during binding, walk only the uninterrupted
// prefix of this gesture. Filtering for a button-up would jump an earlier
// Escape, close, display change or the start of a different gesture.
fn queued_release(state: &Registration, right: bool) -> Option<MSG> {
    let hwnd = state.hwnd;
    let (held, up) = if right {
        (MK_RBUTTON, WM_RBUTTONUP)
    } else {
        (MK_LBUTTON, WM_LBUTTONUP)
    };
    let mut cancelled = false;
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) }.as_bool() && msg.hwnd == hwnd {
        let buttons = msg.wParam.0 as u32 & !(MK_CONTROL.0 | MK_SHIFT.0);
        match msg.message {
            WM_MOUSEMOVE if buttons == held.0 => {}
            WM_KEYDOWN | WM_SYSKEYDOWN if msg.wParam.0 == VK_ESCAPE.0 as usize => {
                // Never redispatch this cancellation (or its repeats) as
                // an idle Escape that would clear selection or quit.
                if cancelled && msg.lParam.0 & (1 << 30) == 0 {
                    return None;
                }
                cancelled = true;
            }
            WM_KEYFIRST..=WM_KEYLAST if !cancelled => {
                // Do not remove or dispatch this unrelated key early.
                // Escape may be hidden behind it until normal dispatch.
                state
                    .rejected_until
                    .set(pending_up(hwnd, up).map(|end| (end, false)));
                return None;
            }
            id if id == up && buttons == 0 && !cancelled => return Some(msg),
            _ => return None,
        }
        // Remove just the verified move or Escape. Don't pump sent messages
        // again between observing the queue head and consuming it.
        let mut taken = MSG::default();
        let flags = PM_REMOVE | PM_QS_INPUT | PM_QS_POSTMESSAGE;
        if !unsafe { PeekMessageW(&mut taken, Some(hwnd), msg.message, msg.message, flags) }
            .as_bool()
        {
            return None;
        }
        if taken != msg {
            if taken.message == WM_QUIT {
                unsafe { PostQuitMessage(taken.wParam.0 as i32) };
            }
            return None;
        }
    }
    None
}

// A quick Escape press/release during binding is invisible to async key
// state. PeekMessage cannot look past another key of the same kind. Pump
// the owner's keyboard prefix in order, just as in the modal drag loop.
// Do not dispatch other windows, repost keys, or eat the next keypress.
fn local_cancelled(hwnd: HWND) -> bool {
    let flags = PM_QS_INPUT | PM_QS_POSTMESSAGE;
    let mut cancelled = false;
    unsafe {
        loop {
            let mut msg = MSG::default();
            if !cancelled
                && ![WM_KEYDOWN, WM_SYSKEYDOWN].into_iter().any(|key| {
                    PeekMessageW(&mut msg, Some(hwnd), key, key, flags | PM_NOREMOVE).as_bool()
                })
            {
                break;
            }
            if !PeekMessageW(
                &mut msg,
                Some(hwnd),
                WM_KEYFIRST,
                WM_KEYLAST,
                flags | PM_NOREMOVE,
            )
            .as_bool()
            {
                break;
            }
            if msg.message == WM_QUIT || msg.hwnd != hwnd {
                return true;
            }
            let escape = matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN)
                && msg.wParam.0 == VK_ESCAPE.0 as usize;
            if cancelled && (!escape || msg.lParam.0 & (1 << 30) == 0) {
                break;
            }
            let mut taken = MSG::default();
            if !PeekMessageW(
                &mut taken,
                Some(hwnd),
                WM_KEYFIRST,
                WM_KEYLAST,
                flags | PM_REMOVE,
            )
            .as_bool()
                || taken != msg
            {
                if taken.message == WM_QUIT {
                    PostQuitMessage(taken.wParam.0 as i32);
                }
                return true;
            }
            if escape {
                cancelled = true;
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if !IsWindow(Some(hwnd)).as_bool() {
                    return true;
                }
            }
        }
        cancelled || GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0
    }
}

impl Controller {
    /// Called on ordinary input dispatch, including intervening mouse
    /// messages. Never let a rejected drag claim a later gesture's Escape.
    pub fn rejected_escape(&self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let Some((up, cancelled)) = self.0.rejected_until.get() else {
            return false;
        };
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN if w.0 == VK_ESCAPE.0 as usize => {
                let consume = (!cancelled || l.0 & (1 << 30) != 0)
                    && pending_up(self.0.hwnd, up.message) == Some(up);
                self.0.rejected_until.set(consume.then_some((up, true)));
                return consume;
            }
            WM_KEYUP | WM_SYSKEYUP if cancelled && w.0 == VK_ESCAPE.0 as usize => {
                self.0.rejected_until.set(None);
            }
            WM_LBUTTONDOWN..=WM_MBUTTONDBLCLK | WM_CANCELMODE | WM_KILLFOCUS => {
                self.0.rejected_until.set(None);
            }
            _ => {}
        }
        false
    }

    pub(super) fn prepare(&self, names: &[OsString], right: bool) -> AppResult<Drag> {
        let state = &self.0;
        let epoch = state.epoch.get();
        if self.active() || !state.valid(epoch) {
            return Err("窗口已关闭或正在处理另一投放".into());
        }
        state.rejected_until.set(None);
        state.starting.set(true);
        let active = Active(state.clone());
        let expected = Sources::capture(names)?;
        if !state.can_commit(epoch) {
            return Err("拖放源或宿主已改变".into());
        }
        let selection = shell::data_object(names, state.dialog_owner)?;
        let data = data::outbound(selection)?;
        let sources = Rc::new(Sources::read(&data)?);
        if *sources != expected {
            return Err("拖放源已改变".into());
        }
        if let Some((image, grip)) = state.host.upgrade().and_then(|h| h.drag_image()) {
            // A disabled drag-image service must not disable drag-and-drop.
            if let Err(e) = image::attach(&data, image, grip) {
                eprintln!("IDragSourceHelper: {e}");
            }
        }
        let allowed = sources.allowed();
        let outgoing = Rc::new(Outgoing {
            identity: data.cast().map_err(shell::error)?,
            sources,
            right,
            epoch,
            finished_here: Default::default(),
        });
        if !state.valid(epoch) || !outgoing.sources.unchanged(&data) || !state.can_commit(epoch) {
            return Err("窗口布局已改变".into());
        }
        state.source.replace(Some(outgoing.clone()));
        let source = Source {
            state: Rc::downgrade(state),
            outgoing,
            data: data.clone(),
        }
        .into();
        Ok(Drag {
            data,
            source,
            allowed,
            _active: active,
        })
    }

    fn begin(&self, names: &[OsString], right: bool) -> AppResult<Option<Drag>> {
        let epoch = self.0.epoch.get();
        match self.prepare(names, right) {
            Err(_) if !self.0.valid(epoch) => Ok(None), // cancelled while binding
            other => other.map(Some),
        }
    }

    pub fn start(&self, names: &[OsString], right: bool) -> AppResult<()> {
        let focus = unsafe { GetFocus() };
        let Some(drag) = self.begin(names, right)? else {
            return Ok(());
        };
        // Shell data binding can itself pump messages. Never start a new
        // global drag after the original button has already been released.
        let button = physical_button(right, unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0);
        if unsafe { GetAsyncKeyState(button.0 as i32) } >= 0 {
            if let Some(msg) = queued_release(&self.0, right)
                && unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } >= 0
            {
                let mut keys =
                    MODIFIERKEYS_FLAGS(msg.wParam.0 as u32 & (MK_SHIFT.0 | MK_CONTROL.0));
                if unsafe { GetKeyState(VK_MENU.0 as i32) } < 0 {
                    keys.0 |= MK_ALT;
                }
                self.local_drop(&drag, right, msg.pt, keys, focus)?;
            }
            return Ok(());
        }
        let mut effect = DROPEFFECT_NONE;
        let result = unsafe { DoDragDrop(&drag.data, &drag.source, drag.allowed, &mut effect) };
        let outgoing = self.0.source.borrow().clone();
        drop(drag);
        // A move result is not authority to unlink anything: optimized Shell
        // moves have already consumed the files. Re-enumerate on completion.
        if result == DRAGDROP_S_DROP
            && let Some(source) = outgoing
            && !source.finished_here.get()
            && let Some(host) = self.0.host.upgrade()
        {
            host.shell_drop(source.sources.shell_changed(effect, true));
        }
        result.ok().map_err(shell::error)
    }

    /// A coalesced move can cross the threshold on the button-up itself.
    /// Starting a new modal loop now could strand capture until the next
    /// click. Deliver only to our own registered target at the release point.
    pub fn release_here(
        &self,
        names: &[OsString],
        right: bool,
        client: Point,
        keys: MODIFIERKEYS_FLAGS,
    ) -> AppResult<()> {
        let hwnd = self.0.hwnd;
        let focus = unsafe { GetFocus() };
        let mut screen = POINT {
            x: client.x,
            y: client.y,
        };
        unsafe { ClientToScreen(hwnd, &mut screen) }
            .ok()
            .map_err(shell::error)?;
        if unsafe { WindowFromPoint(screen) } != hwnd {
            return Ok(());
        }
        let Some(drag) = self.begin(names, right)? else {
            return Ok(());
        };
        self.local_drop(&drag, right, screen, keys, focus)
    }

    fn local_drop(
        &self,
        drag: &Drag,
        right: bool,
        screen: POINT,
        keys: MODIFIERKEYS_FLAGS,
        focus: HWND,
    ) -> AppResult<()> {
        let hwnd = self.0.hwnd;
        let epoch = self.0.epoch.get();
        let cancelled =
            || local_cancelled(hwnd) || unsafe { GetFocus() } != focus || !self.0.valid(epoch);
        if cancelled() || unsafe { WindowFromPoint(screen) } != hwnd {
            return Ok(());
        }
        let target = &self.0.target;
        let pt = POINTL {
            x: screen.x,
            y: screen.y,
        };
        let pressed = keys | if right { MK_RBUTTON } else { MK_LBUTTON };
        let mut effect = drag.allowed;
        unsafe {
            target
                .DragEnter(&drag.data, pressed, pt, &mut effect)
                .map_err(shell::error)?;
            if effect != DROPEFFECT_NONE
                && drag.source.QueryContinueDrag(cancelled(), keys) == DRAGDROP_S_DROP
                && !cancelled()
                && WindowFromPoint(screen) == hwnd
            {
                effect = drag.allowed;
                target
                    .Drop(&drag.data, keys, pt, &mut effect)
                    .map_err(shell::error)?;
            } else {
                target.DragLeave().map_err(shell::error)?;
            }
        }
        Ok(())
    }
}

#[implement(IDropSource)]
struct Source {
    state: Weak<Registration>,
    outgoing: Rc<Outgoing>,
    data: IDataObject,
}

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        let Some(state) = self.state.upgrade() else {
            return DRAGDROP_S_CANCEL;
        };
        let (button, other) = if self.outgoing.right {
            (MK_RBUTTON, MK_LBUTTON)
        } else {
            (MK_LBUTTON, MK_RBUTTON)
        };
        let epoch = self.outgoing.epoch;
        let result = if escape.as_bool()
            || keys.contains(other)
            || keys.contains(MK_MBUTTON)
            || !state.valid(epoch)
        {
            DRAGDROP_S_CANCEL
        } else if keys.contains(button) {
            S_OK
        } else if self.outgoing.sources.unchanged(&self.data) && state.can_commit(epoch) {
            DRAGDROP_S_DROP
        } else {
            DRAGDROP_S_CANCEL
        };
        if result == DRAGDROP_S_CANCEL && state.epoch.get() == epoch {
            state.cancel();
        }
        result
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        // Layout is neither a file transfer nor a request to create a link.
        if self.state.upgrade().is_some_and(|s| s.layout.get())
            && let Ok(cursor) = unsafe { LoadCursorW(None, IDC_ARROW) }
        {
            unsafe { SetCursor(Some(cursor)) };
            return S_OK;
        }
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}
