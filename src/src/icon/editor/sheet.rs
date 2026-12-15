//! A frozen image of this dialog (never the desktop) anchors the cleanup
//! decision to its trigger. Live controls are laid out just once per change.
//! The projection owns pointer hits, not focus. Only the visible, reversible
//! actions are allowed here; a commit requires a fresh native button press.
use super::*;
use crate::pixels::Dib;
use theme::{Canvas, inset};
use ui_core::Family;

pub(super) struct Sheet {
    reason: Prompt,
    editor: Dib,
    content: Option<Dib>,
}

#[derive(Default)]
pub(super) struct Input {
    visible: Cell<Option<(i32, RECT)>>,
    pressed: Cell<Option<(i32, RECT)>>,
    last_down: Cell<Option<(POINT, u32)>>,
}

impl Input {
    // Windows can report the second half of a double click as a fresh DOWN
    // when the first HWND has vanished. Filter only the matching pointer
    // gesture; never inhibit keyboard, accessibility or an unrelated click.
    pub(super) fn repeated_press(&self, msg: &MSG) -> bool {
        if !matches!(msg.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
            return false;
        }
        let id = unsafe { GetDlgCtrlID(msg.hwnd) };
        let last = self
            .last_down
            .replace((id == LAYER).then_some((msg.pt, msg.time)));
        matches!(id, CONFIRM | SAVE)
            && last.is_some_and(|(p, time)| unsafe {
                msg.time.wrapping_sub(time) <= GetDoubleClickTime()
                    && (msg.pt.x - p.x).abs() * 2 <= GetSystemMetrics(SM_CXDOUBLECLK)
                    && (msg.pt.y - p.y).abs() * 2 <= GetSystemMetrics(SM_CYDOUBLECLK)
            })
    }

    fn release(&self, layer: HWND) -> Option<(i32, RECT)> {
        let pressed = self.pressed.take();
        unsafe {
            if GetCapture() == layer {
                let _ = ReleaseCapture();
            }
        }
        pressed
    }
}

impl Dialog<'_> {
    pub fn print_front(&self, dc: HDC, framed: bool) {
        unsafe {
            let Ok(top) = GetTopWindow(Some(self.hwnd)) else {
                return;
            };
            if !IsWindowVisible(top).as_bool() || !matches!(GetDlgCtrlID(top), LAYER | ALERT) {
                return;
            }
            let mut child = RECT::default();
            let mut frame = RECT::default();
            if GetWindowRect(top, &mut child).is_err()
                || GetWindowRect(self.hwnd, &mut frame).is_err()
            {
                return;
            }
            let mut origin = POINT::default();
            if framed {
                origin = POINT {
                    x: frame.left,
                    y: frame.top,
                };
            } else if !ClientToScreen(self.hwnd, &mut origin).as_bool() {
                return;
            }
            let saved = SaveDC(dc);
            let _ = OffsetViewportOrgEx(dc, child.left - origin.x, child.top - origin.y, None);
            IntersectClipRect(dc, 0, 0, child.right - child.left, child.bottom - child.top);
            send(top, WM_PRINTCLIENT, dc.0 as usize, PRF_CLIENT as isize);
            let _ = RestoreDC(dc, saved);
        }
    }

    fn capture_client(&self) -> Option<Dib> {
        let r = self.layout.get().at(0);
        let dib = Dib::new(r.right, r.bottom).ok()?;
        // WM_PRINT/PRF_CHILDREN includes non-client offsets on some themes.
        // Project each live child into its known client coordinates instead.
        let print = |hwnd| send(hwnd, WM_PRINTCLIENT, dib.dc.0 as usize, PRF_CLIENT as isize);
        print(self.hwnd);
        for id in CONTROLS {
            let hwnd = self.child(id);
            if unsafe { IsWindowVisible(hwnd) }.as_bool() {
                let area = self
                    .layout
                    .get()
                    .control(id, self.prompt.get(), self.customized);
                unsafe {
                    let saved = SaveDC(dib.dc);
                    let _ = SetViewportOrgEx(dib.dc, area.left, area.top, None);
                    IntersectClipRect(dib.dc, 0, 0, area.right - area.left, area.bottom - area.top);
                    print(hwnd);
                    let _ = RestoreDC(dib.dc, saved);
                }
            }
        }
        Some(dib)
    }

    pub fn begin_transition(&self, prompt: Option<Prompt>) {
        if let Some(reason) = prompt {
            if self.motion.sheet.get().active()
                && self
                    .sheet
                    .borrow()
                    .as_ref()
                    .is_some_and(|s| s.reason == reason)
            {
                return;
            }
            self.end_transition();
            self.status(Status::Idle);
            // The editor is about to be frozen. An old import error must
            // not linger behind an unrelated cleanup decision.
            let mut badge = self.motion.badge.get();
            badge.snap(0.);
            self.motion.badge.set(badge);
            if !self.colors.get().contrast
                && let Some(editor) = self.capture_client()
            {
                self.sheet.replace(Some(Sheet {
                    reason,
                    editor,
                    content: None,
                }));
            }
        }
    }

    pub fn animate_transition(&self) {
        let opening = self.prompt.get().is_some();
        if !self.moving() || self.sheet.borrow().is_none() {
            self.end_transition();
            return;
        }
        if opening
            && self
                .sheet
                .borrow()
                .as_ref()
                .is_some_and(|s| s.content.is_none())
        {
            let content = self.capture_client();
            if let Some(s) = self.sheet.borrow_mut().as_mut() {
                s.content = content;
            }
        }
        if self
            .sheet
            .borrow()
            .as_ref()
            .is_none_or(|s| s.content.is_none())
        {
            self.end_transition();
            return;
        }
        self.target(&self.motion.sheet, f64::from(opening));
        let r = self.layout.get().at(0);
        let layer = self.child(LAYER);
        if !self.motion.sheet.get().active()
            || unsafe {
                SetWindowPos(
                    layer,
                    Some(HWND_TOP),
                    0,
                    0,
                    r.right,
                    r.bottom,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                )
            }
            .is_err()
        {
            self.end_transition();
        } else {
            invalidate(layer);
        }
    }

    pub fn end_transition(&self) {
        let mut spring = self.motion.sheet.get();
        spring.snap(f64::from(self.prompt.get().is_some()));
        self.motion.sheet.set(spring);
        if self.prompt.get().is_none() {
            self.sheet.take();
        }
        let layer = self.child(LAYER);
        if !layer.is_invalid() {
            self.sheet_input.visible.set(None);
            self.sheet_input.release(layer);
            unsafe {
                let _ = ShowWindow(layer, SW_HIDE);
            }
        }
    }

    pub(super) fn draw_sheet(&self, c: &mut Canvas, projection: bool, painting: bool) {
        if projection && painting {
            self.sheet_input.visible.set(None);
        }
        let snapshot = self.sheet.borrow();
        let progress = self.motion.sheet.get();
        let t = if projection {
            progress.value().clamp(0., 1.015)
        } else {
            1.
        };
        let a = c.colors;
        let layout = self.layout.get();
        let bounds = layout.at(0);
        let Some(s) = snapshot.as_ref().filter(|_| !a.contrast) else {
            c.fill(bounds, a.paper, 0);
            return;
        };
        c.fill(bounds, a.ink, 0);
        composite(c.image.dc, &s.editor, bounds, bounds, 1. - 0.44 * t);

        let id = match s.reason {
            Prompt::Manual => CLEAN,
            Prompt::Full => SAVE,
        };
        let origin = layout.control(id, None, self.customized);
        let target = layout.control(SHEET, Some(s.reason), self.customized);
        // The leading edge lifts first; the base stays at the button until
        // the spring has gathered speed. Reverse along the very same shape.
        let lerp = |a: i32, b: i32, k: f64| (a as f64 + (b - a) as f64 * k).round() as i32;
        let body = rect(
            lerp(origin.left, target.left, t),
            lerp(origin.top, target.top, t * (1.34 - 0.34 * t)),
            lerp(origin.right, target.right, t),
            lerp(origin.bottom, target.bottom, t * t),
        );
        let (start, end, flex) = match a.design.family() {
            Family::Island => (7, 14, 8),
            Family::Deck => (4, 6, 3),
            Family::Index => (2, 2, 0),
        };
        let radius = lerp(layout.px(start), layout.px(end), t)
            + (progress.velocity().abs().min(12.) * layout.px(flex) as f64 / 12.).round() as i32
                * i32::from(projection);
        let from = if id == SAVE { a.blue } else { a.paper };
        c.panel(
            body,
            // Meet the projected text's paper before the text appears;
            // otherwise a second rectangular panel shows through on Deck.
            theme::mix(from, a.paper, ((t / 0.30).min(1.) * 255.) as u32),
            a.border,
            radius,
        );
        if !projection {
            return;
        }
        if t < 0.25 {
            composite(c.image.dc, &s.editor, origin, origin, 1. - t * 4.);
        }
        if painting
            && self.prompt.get().is_none()
            && id == CLEAN
            && (body.bottom <= origin.top || t < 0.125)
        {
            self.sheet_input.visible.set(Some((CLEAN, origin)));
        }
        if let Some(content) = s.content.as_ref()
            && t > 0.30
        {
            let inner = inset(target, layout.px(14));
            // Keep the heading, warning and both actions together while
            // the panel widens. At rest we return to native, unscaled text.
            let w = inner.right - inner.left;
            let h = inner.bottom - inner.top;
            let width = (body.right - body.left - layout.px(28)).min(w);
            let height = (width * h) / w.max(1);
            let x = (body.left + body.right - width) / 2;
            let y = (body.top + body.bottom - height) / 2;
            let area = rect(x, y, x + width, y + height);
            composite(c.image.dc, content, area, inner, (t - 0.30) / 0.64);
            // Map Back through the exact source/destination rectangles of
            // the last paint. A newer animation tick or WM_PRINT can run
            // before a pointer event without changing what's on screen.
            if painting && self.prompt.get().is_some() && width > 0 && height > 0 {
                let back = layout.control(CANCEL, Some(s.reason), self.customized);
                let px = |v| x + (v - inner.left) * width / w;
                let py = |v| y + (v - inner.top) * height / h;
                let hit = rect(px(back.left), py(back.top), px(back.right), py(back.bottom));
                self.sheet_input.visible.set(Some((CANCEL, hit)));
            }
        }
    }
}

fn composite(dc: HDC, src: &Dib, r: RECT, at: RECT, opacity: f64) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return;
    }
    let blend = BLENDFUNCTION {
        SourceConstantAlpha: (opacity.clamp(0., 1.) * 255.).round() as u8,
        ..Default::default()
    };
    unsafe {
        let _ = AlphaBlend(
            dc,
            r.left,
            r.top,
            w,
            h,
            src.dc,
            at.left,
            at.top,
            at.right - at.left,
            at.bottom - at.top,
            blend,
        );
    }
}

pub(super) unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    unsafe {
        if let Ok(parent) = GetParent(hwnd)
            && let Some(d) = dialog(parent)
        {
            let input = &d.sheet_input;
            match msg {
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    if let Some((id, area)) = input.visible.get()
                        && PtInRect(&area, point(l)).as_bool()
                    {
                        input.pressed.set(Some((id, area)));
                        SetCapture(hwnd);
                    }
                    return LRESULT(0);
                }
                WM_LBUTTONUP => {
                    if let Some((id, area)) = input.release(hwnd)
                        && PtInRect(&area, point(l)).as_bool()
                        && (id == CANCEL) == d.prompt.get().is_some()
                        && let Err(e) = d.command(id)
                    {
                        d.finish(Err(e));
                    }
                    return LRESULT(0);
                }
                WM_CANCELMODE | WM_CAPTURECHANGED => {
                    input.release(hwnd);
                }
                WM_ERASEBKGND => return LRESULT(1),
                WM_PAINT | WM_PRINTCLIENT => return d.paint(hwnd, msg, w),
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
