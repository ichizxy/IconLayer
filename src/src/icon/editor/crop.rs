//! Translate native input and own the stage's focus and capture. The crop
//! itself (including the drag anchor) lives in ui-core.
use super::*;
use ui_core::{Point, crop::Direction};

fn local(l: LPARAM) -> Point {
    let POINT { x, y } = point(l);
    Point { x, y }
}

impl Dialog<'_> {
    pub fn end_drag(&self) {
        unsafe {
            if self.drag.take().is_some() {
                self.contact(false);
                if GetCapture() == self.child(STAGE) {
                    let _ = ReleaseCapture();
                }
            }
        }
    }

    pub fn drag_to(&self, l: LPARAM) {
        if let Some(drag) = self.drag.get() {
            let next = drag.to(local(l));
            // Panning never alters the native zoom thumb.
            if next != self.crop.get() {
                self.reflect(next);
            }
        }
    }

    pub fn zoom(&self, steps: i32) {
        if !self.editable() || steps == 0 {
            return;
        }
        self.end_drag();
        self.status(Status::Idle);
        self.update(self.crop.get().zoom(steps));
    }

    pub fn wheel(&self, w: WPARAM) {
        let delta = self.wheel.get() + (w.0 >> 16) as i16 as i32;
        self.wheel.set(delta % WHEEL_DELTA as i32);
        self.zoom(delta / WHEEL_DELTA as i32);
    }

    fn nudge(&self, direction: Direction) {
        self.status(Status::Idle);
        let coarse = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        self.update(self.crop.get().nudge(direction, coarse));
    }

    fn key(&self, key: VIRTUAL_KEY) -> bool {
        self.end_drag();
        match key {
            VK_HOME => self.reset(),
            VK_ADD | VK_OEM_PLUS => self.zoom(1),
            VK_SUBTRACT | VK_OEM_MINUS => self.zoom(-1),
            VK_LEFT => self.nudge(Direction::Left),
            VK_RIGHT => self.nudge(Direction::Right),
            VK_UP => self.nudge(Direction::Up),
            VK_DOWN => self.nudge(Direction::Down),
            _ => return false,
        }
        true
    }
}

// A focusable child, rather than a hit-tested patch of the dialog, gives the
// crop a keyboard position, accessible name and a real mouse capture owner.
pub(super) unsafe extern "system" fn stage_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    unsafe {
        if let Ok(parent) = GetParent(hwnd)
            && let Some(d) = dialog(parent)
        {
            match msg {
                WM_GETDLGCODE => return LRESULT(DLGC_WANTARROWS as isize),
                WM_LBUTTONDOWN if d.editable() => {
                    d.status(Status::Idle);
                    let _ = SetFocus(Some(hwnd));
                    SetCapture(hwnd);
                    d.drag
                        .set(Some(d.crop.get().drag(local(l), d.layout.get().frame())));
                    d.contact(true);
                    return LRESULT(0);
                }
                WM_MOUSEMOVE | WM_LBUTTONUP if d.drag.get().is_some() => {
                    d.drag_to(l);
                    if msg == WM_LBUTTONUP {
                        d.end_drag();
                    }
                    return LRESULT(0);
                }
                WM_CAPTURECHANGED if d.drag.take().is_some() => d.contact(false),
                WM_CANCELMODE | WM_KILLFOCUS => {
                    d.end_drag();
                    invalidate(hwnd);
                }
                WM_SETFOCUS => invalidate(hwnd),
                WM_KEYDOWN if d.editable() && d.key(VIRTUAL_KEY(w.0 as u16)) => return LRESULT(0),
                WM_ERASEBKGND => return LRESULT(1),
                WM_PAINT | WM_PRINTCLIENT => return d.paint(hwnd, msg, w),
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
