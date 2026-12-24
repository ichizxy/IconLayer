//! Host the sample on the dialog's own surface. It never takes focus,
//! acquires capture or writes back to the workspace being edited.
use super::*;
use std::time::Instant;

impl Dialog {
    pub(super) fn sample_area(&self) -> Option<RECT> {
        self.look.borrow().form.sample(self.page.get()).map(native)
    }

    fn project_sample(&self, area: RECT, animate: bool) -> AppResult<()> {
        let draft = self.current();
        let panel = draft.panel(self.panel).ok_or("找不到收纳盒")?;
        let scale = self.look.borrow().scale;
        let mut live = self.live.borrow_mut();
        live.sync(panel, scale.design, scale.dpi, area, animate)?;
        live.icons(
            self.icon_style.get(),
            self.shape.get().unwrap_or(self.inherited.get()),
            self.crop.get().unwrap_or(self.parent_crop.get()),
        );
        Ok(())
    }

    pub(super) fn sync_sample(&self) -> AppResult<()> {
        let Some(area) = self.sample_area() else {
            self.over_sample.set(false);
            self.live.take();
            return Ok(());
        };
        self.project_sample(area, self.animate.get() && !self.look.borrow().contrast)?;
        self.present_sample(area, true);
        Ok(())
    }

    fn present_sample(&self, area: RECT, mut repaint: bool) {
        if self.live.borrow().active()
            && unsafe { IsWindowVisible(self.hwnd).as_bool() && !IsIconic(self.hwnd).as_bool() }
            && !self.motion.request()
        {
            if let Err(e) = self.project_sample(area, false) {
                self.failed(e);
            }
            repaint = true;
        }
        if repaint {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), Some(&area), false);
            }
        }
    }

    pub(super) fn sample_frame(&self, now: Instant) {
        let active = self.live.borrow().active();
        if active && let Some(area) = self.sample_area() {
            let dirty = self.live.borrow_mut().tick(now);
            self.present_sample(area, dirty);
        }
    }

    pub(super) fn sample_hover(&self, at: Option<POINT>) {
        let Some(area) = self.sample_area() else {
            return;
        };
        let at = at.filter(|&p| unsafe { PtInRect(&area, p) }.as_bool());
        let was_over = self.over_sample.replace(at.is_some());
        if !was_over {
            if at.is_none() {
                return;
            }
            let mut info = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                ..Default::default()
            };
            unsafe {
                let _ = TrackMouseEvent(&mut info);
            }
        }
        let dirty = self.live.borrow_mut().hover(at);
        self.present_sample(area, dirty);
    }

    /// WM_MOUSEWHEEL can be addressed to a focused trackbar, not the HWND
    /// under the pointer. Route before IsDialogMessage can adjust its value.
    pub(super) fn sample_wheel(&self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let Some(area) = self.sample_area() else {
            return false;
        };
        let mut p = point(l);
        if !unsafe {
            GetCapture().is_invalid()
                && ScreenToClient(self.hwnd, &mut p).as_bool()
                && PtInRect(&area, p).as_bool()
        } || send(self.child(SCREEN), CB_GETDROPPEDSTATE, 0, 0) != 0
        {
            return false;
        }
        let delta = (w.0 >> 16) as i16 as i32;
        let dirty = self.live.borrow_mut().wheel(
            if msg == WM_MOUSEHWHEEL { -delta } else { delta },
            msg == WM_MOUSEHWHEEL || w.0 & 4 != 0,
        );
        self.present_sample(area, dirty);
        true
    }
}
