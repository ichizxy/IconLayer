use super::*;
use crate::platform::windows::blank_input as input;
impl Manager {
    pub(super) fn blank_allowed(&self) -> bool {
        self.include_shell
            && self.desktop_session.enabled()
            && self.requested_enabled
            && self.model.config().preferences.double_click_desktop
            && !self.dialog_active
            && self.port.drag_source.borrow().is_none()
    }
    pub(super) fn blank_message(&mut self, message: u32) {
        let allowed = self.blank_allowed();
        let result = if let Some(blank) = &mut self.blank {
            match message {
                input::GESTURE => blank.gesture(allowed),
                input::READY => blank.completed(allowed, self.controller),
                input::RESTORE => blank.show(),
                _ => Ok(()),
            }
        } else {
            Ok(())
        };
        self.update_visibility();
        if let Err(error) = result {
            self.report(&format!("桌面显隐未完成：{error}"));
        }
    }
}
