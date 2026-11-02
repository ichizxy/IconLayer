use super::*;

impl Manager {
    /// Upload complete frames while windows are hidden, before excluding Explorer.
    pub(super) fn prepare_takeover(&mut self) -> AppResult<()> {
        if !self.include_shell {
            return Ok(());
        }
        let monitors = desktop::monitors();
        if monitors.is_empty() {
            return Err("显示器不可用，未接管桌面".into());
        }
        for monitor in &monitors {
            if !self.boxes.values().any(|cell| {
                let state = cell.borrow();
                state.app.desktop_surface
                    && state.app.layout.monitor == monitor.name
                    && state.app.layout.rect == monitor.work
            }) {
                return Err("散放窗口尚未覆盖全部显示器，未接管桌面".into());
            }
        }
        for cell in self.boxes.values() {
            let mut state = cell.borrow_mut();
            if let Some(error) = &state.error {
                return Err(error.clone().into());
            }
            if !state.owns_surface(state.front)
                || !state.owns_surface(state.back)
                || state.drop_registration.is_none()
            {
                return Err("桌面窗口或拖放注册未就绪，未接管桌面".into());
            }
            let State {
                renderer,
                back,
                front,
                app,
                view,
                region_input,
                ..
            } = &mut *state;
            renderer.draw(*back, *front, app, view, *region_input)?;
        }
        self.restack()?;
        Ok(())
    }
    pub(super) fn check_guard(&mut self) {
        if self.include_shell && self.desktop_session.enabled() {
            if let Err(error) = self.desktop_session.enable() {
                self.requested_enabled = false;
                self.requested_shown = false;
                self.update_visibility();
                self.report(&error.to_string());
            }
        }
    }
}
impl Port {
    pub fn has_desktop_surfaces(&self) -> bool {
        self.manager.upgrade().is_some_and(|cell| {
            cell.try_borrow()
                .is_ok_and(|m| m.include_shell && m.desktop_session.enabled())
        })
    }
    pub fn desktop_double_click(&self) {
        let allowed = self
            .manager
            .upgrade()
            .is_some_and(|cell| cell.try_borrow().is_ok_and(|m| m.blank_allowed()));
        if allowed {
            self.send(Action::ToggleBoxes);
        }
    }
}
