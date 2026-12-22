//! Desktop cell spacing, independent of container padding and icon artwork.
use super::*;
use desktop_settings::GRID_RANGE;

impl Dialog {
    pub(super) fn grid_track(&self, id: i32) -> AppResult<()> {
        self.track(id, *GRID_RANGE.start(), *GRID_RANGE.end(), 8)?;
        Ok(())
    }

    pub(super) fn sync_grid(&self, spacing: Option<(u16, u16)>) {
        let (width, height) =
            spacing.unwrap_or(GRID_PRESETS[(GRID_STANDARD - GRID_COMPACT) as usize]);
        for (id, value) in [(GRID_WIDTH, width), (GRID_HEIGHT, height)] {
            let h = child(self.hwnd, id);
            send(h, TBM_SETPOS, 1, value as _);
            unsafe {
                let _ = EnableWindow(h, spacing.is_some());
            }
            invalidate(h);
        }
    }

    fn grid_values(&self) -> (u16, u16) {
        // TBM_GETPOS is WM_USER in commctrl.h.
        let read = |id| send(child(self.hwnd, id), WM_USER, 0, 0) as u16;
        (read(GRID_WIDTH), read(GRID_HEIGHT))
    }

    pub(super) fn grid_command(&self, id: i32) {
        let next = match id {
            GRID_SYSTEM => None,
            GRID_CUSTOM => Some(self.custom_grid.get().unwrap_or_else(|| self.grid_values())),
            _ => Some(GRID_PRESETS[(id - GRID_COMPACT) as usize]),
        };
        if self.draft.borrow().grid_spacing != next {
            self.draft.borrow_mut().grid_spacing = next;
            self.sync_grid(next);
            self.grid_changed();
        }
    }

    pub(super) fn grid_scroll(&self) {
        let pair = self.grid_values();
        if !self
            .draft
            .borrow()
            .grid_spacing
            .is_some_and(|old| old != pair)
        {
            return;
        }
        self.custom_grid.set(Some(pair));
        self.draft.borrow_mut().grid_spacing = Some(pair);
        if !checked(self.hwnd, GRID_CUSTOM) {
            self.radio(GRID_SYSTEM..=GRID_CUSTOM, GRID_CUSTOM);
            self.select();
        }
        self.grid_changed();
    }

    pub(super) fn grid_changed(&self) {
        invalidate(self.hwnd);
        // A synchronous track notification can arrive inside GetMessageW.
        if !self.grid_pending.replace(true) {
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            }
        }
    }
}
