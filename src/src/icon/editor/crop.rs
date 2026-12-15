//! Keep the selection in source pixels, not screen coordinates. One integer
//! square drives both views, the drag origin and the final high-quality crop.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Crop {
    pub left: i32,
    pub top: i32,
    pub side: i32,
}

impl Crop {
    pub fn centered(src: &Image) -> Self {
        let side = src.w.min(src.h);
        Self {
            left: (src.w - side) / 2,
            top: (src.h - side) / 2,
            side,
        }
    }

    pub fn shifted(self, src: &Image, dx: i32, dy: i32) -> Self {
        Self {
            left: (self.left + dx).clamp(0, src.w - self.side),
            top: (self.top + dy).clamp(0, src.h - self.side),
            ..self
        }
    }

    pub fn zoomed(self, src: &Image, side: i32) -> Self {
        let side = side.clamp(1, src.w.min(src.h));
        let inset = self.side / 2 - side / 2;
        Self { side, ..self }.shifted(src, inset, inset)
    }

    // A linear slider over a 16k photo would put all high zoom levels on
    // the last pixel. Distribute the stops logarithmically instead.
    pub fn slider(self, src: &Image) -> i32 {
        let full = src.w.min(src.h) as f64;
        if full == 1.0 {
            return 0;
        }
        (1000.0 * (full / self.side as f64).log(full)).round() as i32
    }

    pub fn at_slider(self, src: &Image, tick: i32) -> Self {
        let full = src.w.min(src.h) as f64;
        self.zoomed(src, full.powf(1.0 - tick as f64 / 1000.0).round() as i32)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    origin: POINT,
    crop: Crop,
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
        if let Some(Drag { origin, crop }) = self.drag.get() {
            let p = point(l);
            let frame = self.layout.get().frame();
            let delta = |d| {
                (d as f64 * crop.side as f64 / (frame.right - frame.left) as f64).round() as i32
            };
            let next = crop.shifted(
                &self.image.borrow(),
                delta(origin.x - p.x),
                delta(origin.y - p.y),
            );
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
        let crop = self.crop.get();
        // Always advance by at least one source pixel, even for small ICOs.
        let scaled = (crop.side as f64 * 2f64.powf(-steps as f64 / 6.0)).round() as i32;
        let side = if steps > 0 {
            scaled.min(crop.side - 1)
        } else {
            scaled.max(crop.side + 1)
        };
        let next = crop.zoomed(&self.image.borrow(), side);
        self.update(next);
    }

    pub fn wheel(&self, w: WPARAM) {
        let delta = self.wheel.get() + (w.0 >> 16) as i16 as i32;
        self.wheel.set(delta % 120);
        self.zoom(delta / 120);
    }

    fn key(&self, key: VIRTUAL_KEY) -> bool {
        self.end_drag();
        match key {
            VK_HOME => self.reset(),
            VK_ADD | VK_OEM_PLUS => self.zoom(1),
            VK_SUBTRACT | VK_OEM_MINUS => self.zoom(-1),
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                self.status(Status::Idle);
                let step = if unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 {
                    10
                } else {
                    1
                };
                let dx = i32::from(key == VK_LEFT) - i32::from(key == VK_RIGHT);
                let dy = i32::from(key == VK_UP) - i32::from(key == VK_DOWN);
                let next = self
                    .crop
                    .get()
                    .shifted(&self.image.borrow(), dx * step, dy * step);
                self.update(next);
            }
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
                    d.drag.set(Some(Drag {
                        origin: point(l),
                        crop: d.crop.get(),
                    }));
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
