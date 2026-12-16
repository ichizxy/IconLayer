//! Only a mounted daily surface can authorize discovery. Consumers update
//! the retained canvas first; WM_PAINT remains the sole animation/ULW path.
use super::*;
use crate::{model::Rect, wallpaper::Feed};
#[cfg(test)]
mod tests;

impl State {
    fn wallpaper_bounds(&self) -> Option<Rect> {
        // The retained canvas can still show the old design until the next paint.
        if !self.desktop.board.design().capabilities().wallpaper_blur
            || !self.desktop.view().visible
        {
            return None;
        }
        self.canvas.wallpaper_bounds()
    }
}

impl Surface {
    fn wallpaper_target(&self, state: &State) -> Option<Rect> {
        if !state.source.layer
            || !state.layered
            || state.suspended
            || self.activity.closed()
            || self.controls != Controls::Interactive
            || self.trial.is_some()
            || self.tray.is_none()
            || !self.settings.live_wallpaper()
        {
            return None;
        }
        let bounds = state.wallpaper_bounds()?;
        let session = state.session.as_ref()?.upgrade()?;
        // Reconfirm the guard before starting. Once mounted, observe_session
        // already owns the live checks, suspension and shutdown.
        if !self.wallpaper.active() {
            session.check().ok()?;
        }
        Some(bounds)
    }

    pub(super) fn sync_wallpaper(&self) {
        let target = self.wallpaper_target(&self.state.borrow());
        if self.wallpaper.sync(target) {
            self.clear_wallpaper();
        }
    }

    pub(super) fn stop_wallpaper(&self) {
        if self.wallpaper.sync(None) {
            self.clear_wallpaper();
        }
    }

    fn clear_wallpaper(&self) {
        if self.state.borrow_mut().canvas.set_wallpaper(None) && !self.activity.closed() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    pub(super) fn revoke_wallpaper_if_needed(&self) {
        // A settings commit calls redraw immediately, before the next paint.
        if self.wallpaper.active()
            && self
                .state
                .try_borrow_mut()
                .is_ok_and(|s| self.wallpaper_target(&s).is_none())
        {
            self.stop_wallpaper();
        }
    }

    pub(super) fn wallpaper_ready(&self) {
        self.revoke_wallpaper_if_needed();
        self.receive_wallpaper(&self.wallpaper);
    }

    fn receive_wallpaper(&self, feed: &Feed) {
        if ui_core::budget::admit_wallpaper(self.shelf_pulse.on_cadence(), || feed.defer()) {
            self.apply_wallpaper(feed);
        }
    }

    pub(super) fn resume_wallpaper(&self) {
        #[cfg(test)]
        self.resume_test_wallpaper();
        if self.wallpaper.resume() {
            self.revoke_wallpaper_if_needed();
            self.apply_wallpaper(&self.wallpaper);
        }
    }

    fn apply_wallpaper(&self, feed: &Feed) {
        let state = self.state.try_borrow_mut();
        let Some(frame) = feed.take(state.is_ok()) else {
            return;
        };
        if let Ok(mut state) = state
            && state.canvas.set_wallpaper(frame)
        {
            // Do not restart a shelf deadline or allow a stream of posts
            // to outrun WM_PAINT. Release backpressure only after EndPaint.
            if unsafe { InvalidateRect(Some(self.hwnd), None, false) }.as_bool() {
                return;
            }
        }
        feed.painted();
    }
}
