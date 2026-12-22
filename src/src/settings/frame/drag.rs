//! Only the two settings dialogs opt out of the modal SC_MOVE mouse loop.
//! Keep dispatching the owner's messages; never drain or reorder its queue.
use super::{Controls, HEADER, hit, point, px};
use std::cell::Cell;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::SystemServices::MK_LBUTTON,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy)]
struct Grip {
    start: RECT,
    down: POINT,
    start_dpi: i32,
    at: POINT,
    offset: POINT,
    size: SIZE,
    dpi: i32,
}

fn monitor(area: &RECT) -> HMONITOR {
    unsafe { MonitorFromRect(area, MONITOR_DEFAULTTONEAREST) }
}

impl Grip {
    fn rect(self) -> RECT {
        let left = self.at.x - self.offset.x;
        let top = self.at.y - self.offset.y;
        RECT {
            left,
            top,
            right: left + self.size.cx,
            bottom: top + self.size.cy,
        }
    }

    // Derive from the press, not from rounded intermediate sizes.
    fn fit(mut self, area: RECT, dpi: i32) -> Self {
        let width = area.right - area.left;
        let x = (self.down.x - self.start.left) * width / (self.start.right - self.start.left);
        let y = (self.down.y - self.start.top) * dpi / self.start_dpi;
        self.offset = POINT { x, y };
        self.size = SIZE {
            cx: width,
            cy: area.bottom - area.top,
        };
        self.dpi = dpi;
        self
    }
}

#[derive(Clone, Copy)]
enum Target {
    Move(POINT),
    Release(POINT),
    Restore,
}

#[derive(Default)]
pub(crate) struct CaptionDrag {
    grip: Cell<Option<Grip>>,
    placing: Cell<bool>,
    pending: Cell<Option<Target>>,
    frame_point: Cell<Option<POINT>>,
    deferred_size: Cell<Option<(i32, RECT, HMONITOR)>>,
    escaped: Cell<bool>,
    #[cfg(test)]
    pub(super) test_point: Cell<Option<POINT>>,
}

impl CaptionDrag {
    fn begin(&self, hwnd: HWND, l: LPARAM, dpi: i32) {
        unsafe {
            if self.placing.get()
                || !GetCapture().is_invalid()
                || hit(hwnd, l, dpi).0 != HTCAPTION as isize
            {
                return;
            }
            // WM_MOUSEACTIVATE normally did this already. Never move focus
            // out of an edit control in an already active window.
            if GetActiveWindow() != hwnd {
                let _ = SetActiveWindow(hwnd);
            }
            let mut start = RECT::default();
            if GetWindowRect(hwnd, &mut start).is_err() || !GetCapture().is_invalid() {
                return;
            }
            let down = point(l);
            let offset = POINT {
                x: down.x - start.left,
                y: down.y - start.top,
            };
            SetCapture(hwnd);
            if GetCapture() == hwnd {
                self.grip.set(Some(Grip {
                    start,
                    down,
                    start_dpi: dpi,
                    at: down,
                    offset,
                    size: SIZE {
                        cx: start.right - start.left,
                        cy: start.bottom - start.top,
                    },
                    dpi,
                }));
            }
        }
    }

    pub(crate) fn stop(&self, hwnd: HWND) {
        self.pending.take();
        self.frame_point.take();
        if self.grip.take().is_some() && unsafe { GetCapture() } == hwnd {
            // ReleaseCapture sends WM_CAPTURECHANGED synchronously.
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    fn cursor(&self) -> Option<POINT> {
        // A MOVE is just a wakeup. Its client coordinates may refer to a
        // window position many moves ago.
        #[cfg(test)]
        if crate::session::isolated() {
            // A scripted MOVE without a sample uses its signed client
            // coordinates, never the cursor on the interactive desktop.
            return self.test_point.get();
        }
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p) }.ok().map(|_| p)
    }

    // SetWindowPos updates the HWND long before DWM finishes composing it.
    // Place the first sample immediately. Between frames keep only the
    // latest screen point, including a reversal back to the current grip.
    fn follow(&self, hwnd: HWND, motion: &Controls, at: POINT) {
        if self.frame_point.get().is_none() && self.grip.get().is_none_or(|g| g.at == at) {
            return;
        }
        if self.frame_point.replace(Some(at)).is_none() {
            self.place(hwnd, Target::Move(at));
        }
        self.request_frame(hwnd, motion);
    }

    // DPI and accessibility changes can also reset the shared clock.
    pub(crate) fn request_frame(&self, hwnd: HWND, motion: &Controls) {
        if self.frame_point.get().is_some()
            && !motion.request()
            && let Some(at) = self.frame_point.take()
        {
            self.place(hwnd, Target::Move(at));
        }
    }

    pub(crate) fn frame(&self, hwnd: HWND, motion: &Controls) {
        if let Some(at) = self.frame_point.take() {
            self.follow(hwnd, motion, at);
        }
    }

    fn place(&self, hwnd: HWND, target: Target) {
        // SetWindowPos may reenter us (including on a DPI transition).
        // One pending destination, never a path; UP/Esc beats further moves.
        if !matches!(
            self.pending.get(),
            Some(Target::Release(_) | Target::Restore)
        ) {
            self.pending.set(Some(target));
        }
        if self.placing.replace(true) {
            return;
        }
        while let Some(target) = self.pending.take() {
            let Some(mut grip) = self.grip.get() else {
                break;
            };
            if matches!(target, Target::Move(at) if at == grip.at) {
                continue;
            }
            let mut r = RECT::default();
            if unsafe { GetCapture() } != hwnd || unsafe { GetWindowRect(hwnd, &mut r) }.is_err() {
                self.stop(hwnd);
                break;
            }
            let (x, y) = match target {
                Target::Restore => {
                    grip.at = grip.down;
                    self.grip.set(Some(grip));
                    (grip.start.left, grip.start.top)
                }
                Target::Move(at) | Target::Release(at) => {
                    grip.at = at;
                    self.grip.set(Some(grip));
                    let x = at.x - grip.offset.x;
                    let y = at.y - grip.offset.y;
                    if matches!(target, Target::Release(_)) {
                        reachable(at, x, y, r.right - r.left, grip.dpi)
                    } else {
                        (x, y)
                    }
                }
            };
            let failed = (x, y) != (r.left, r.top)
                && unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        x,
                        y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                }
                .is_err();
            if failed || !matches!(target, Target::Move(_)) {
                self.stop(hwnd);
            }
        }
        self.placing.set(false);
    }

    /// At a mixed-DPI seam, resizing under the pointer can put most of
    /// the window back on the previous monitor. Keep the current size AND
    /// grip until both sizes agree. Never snap to the work-area edge.
    pub(crate) fn resized(&self, area: RECT, dpi: i32) -> Option<RECT> {
        self.deferred_size.take();
        let Some(grip) = self.grip.get() else {
            return Some(area);
        };
        // Even the suggested rectangle can already be on the wrong side.
        // Compare both sizes anchored at the actual pointer instead.
        let target = monitor(&grip.rect());
        let next = grip.fit(area, dpi);
        if monitor(&next.rect()) != target {
            self.deferred_size.set(Some((dpi, area, target)));
            return None;
        }
        self.grip.set(Some(next));
        Some(next.rect())
    }

    pub(crate) fn retry_size(&self, hwnd: HWND) -> Option<(u32, RECT)> {
        let (dpi, area, target) = self.deferred_size.get()?;
        let placed = self.grip.get()?.fit(area, dpi).rect();
        if monitor(&placed) != target
            || unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) } != target
        {
            return None;
        }
        self.deferred_size.take();
        Some((dpi as u32, placed))
    }

    /// Called for the window and its children before dialog shortcuts.
    pub(crate) fn filter(&self, hwnd: HWND, msg: &MSG) -> bool {
        if msg.hwnd == hwnd && msg.message == WM_LBUTTONUP && self.grip.get().is_some() {
            // The pointer may already have moved on without us.
            self.place(hwnd, Target::Release(msg.pt));
            return true;
        }
        if msg.wParam.0 == VK_ESCAPE.0 as usize {
            match msg.message {
                WM_KEYUP => self.escaped.set(false),
                WM_KEYDOWN if self.grip.get().is_some() => {
                    self.escaped.set(true);
                    self.place(hwnd, Target::Restore);
                    return true;
                }
                WM_KEYDOWN => return self.escaped.get() && msg.lParam.0 & (1 << 30) != 0,
                _ => {}
            }
        }
        // A focused field must not save the draft or change values during
        // caption capture. Leave system keys (Alt+Space, Alt+F4) alone.
        self.grip.get().is_some()
            && matches!(
                msg.message,
                WM_KEYDOWN | WM_KEYUP | WM_CHAR | WM_DEADCHAR | WM_UNICHAR | WM_IME_CHAR
            )
    }

    pub(crate) fn message(
        &self,
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        motion: &Controls,
        dpi: impl FnOnce() -> i32,
    ) -> bool {
        match msg {
            WM_NCLBUTTONDOWN if w.0 == HTCAPTION as usize => {
                self.begin(hwnd, l, dpi());
                return true;
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if self.grip.get().is_some() => {
                if msg == WM_MOUSEMOVE && w.0 & MK_LBUTTON.0 as usize == 0 {
                    self.stop(hwnd);
                } else if msg == WM_MOUSEMOVE
                    && let Some(at) = self.cursor()
                {
                    self.follow(hwnd, motion, at);
                } else {
                    // Synchronous UP has no MSG.pt. Its signed client point
                    // also works for MOVE if no live cursor is available.
                    let mut at = point(l);
                    if !unsafe { ClientToScreen(hwnd, &mut at) }.as_bool() {
                        self.stop(hwnd);
                    } else if msg == WM_LBUTTONUP {
                        self.place(hwnd, Target::Release(at));
                    } else {
                        self.follow(hwnd, motion, at);
                    }
                }
                return true;
            }
            WM_CANCELMODE | WM_CAPTURECHANGED | WM_DESTROY | WM_NCDESTROY | WM_ENTERMENULOOP => {
                self.stop(hwnd)
            }
            WM_ACTIVATE if w.0 & 0xffff == WA_INACTIVE as usize => self.stop(hwnd),
            WM_SHOWWINDOW | WM_ACTIVATEAPP if w.0 == 0 => self.stop(hwnd),
            WM_SIZE if w.0 == SIZE_MINIMIZED as usize => self.stop(hwnd),
            WM_KILLFOCUS if !unsafe { IsChild(hwnd, HWND(w.0 as _)) }.as_bool() => self.stop(hwnd),
            _ => {}
        }
        false
    }
}

// Let a drag straddle displays, but leave a usable strip of blank title bar
// on the pointer's work area even if released over a taskbar or display gap.
fn reachable(at: POINT, x: i32, y: i32, width: i32, dpi: i32) -> (i32, i32) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        if !GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
            return (x, y);
        }
    }
    let r = info.rcWork;
    let strip = px(HEADER, dpi);
    (
        x.max(r.left + 2 * strip - width).min(r.right - strip),
        y.min(r.bottom - strip).max(r.top),
    )
}
