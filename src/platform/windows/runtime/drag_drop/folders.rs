use super::*;
impl Target {
    pub(super) fn folder_marker(&self, intent: DropIntent, point: &POINTL) {
        if !self.lease.valid() {
            return;
        }
        let folder = self.session.borrow().as_ref().is_some_and(|s| s.folder);
        let Some(cell) = self.state.upgrade() else {
            return;
        };
        let Ok(mut state) = cell.try_borrow_mut() else {
            return;
        };
        if !state.shown || !state.owns_surface(state.front) {
            return;
        }
        let mut local = POINT {
            x: point.x,
            y: point.y,
        };
        let marker = if folder
            && intent == DropIntent::Map
            && unsafe { windows_sys::Win32::Graphics::Gdi::ScreenToClient(state.front, &mut local) }
                != 0
        {
            state
                .view
                .folder_drop_spot(&state.app, local.x, local.y)
                .map(|s| s.marker)
        } else {
            None
        };
        if state.app.folder_drop_marker != marker {
            state.app.folder_drop_marker = marker;
            state.redraw();
        }
    }
    pub(super) fn clear_folder_marker(&self) {
        if !self.lease.valid() {
            return;
        }
        if let Some(cell) = self.state.upgrade() {
            if let Ok(mut state) = cell.try_borrow_mut() {
                if state.app.folder_drop_marker.take().is_some() && state.owns_surface(state.front)
                {
                    state.redraw();
                }
            }
        }
    }
}
