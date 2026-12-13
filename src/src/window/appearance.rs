//! The tray, menu and keyboard all commit the same effective view. The
//! desktop model is staged before saving: a capacity or storage error cannot
//! leave a partly applied theme, new undo step or stale image cache.
use super::*;
use crate::settings::{Preferences as Appearance, Session};

#[cfg(test)]
mod size_tests;
#[cfg(test)]
mod tests;

fn start_size(desktop: &mut Desktop, settings: &Session, prefs: &Appearance) {
    if let Some(size) = prefs.size {
        if desktop.set_icon_size(Some(size)).is_err() {
            // A saved zoom that no longer fits must not prevent a
            // pixel-exact start on a smaller desktop or overwrite it.
            eprintln!(r#"{{"settings":"size","fallback":"system"}}"#);
            settings.start_view(prefs.mode, None);
        }
        desktop.clear_history();
    }
}

impl State {
    pub(super) fn start_settings(&mut self, daily: bool) -> Session {
        let settings = Session::new(daily, self.checkboxes);
        if !daily {
            settings.start_view(menu::Mode::Native, self.desktop.icon_size());
            return settings;
        }
        let prefs = settings.current();
        start_size(&mut self.desktop, &settings, &prefs);
        self.set_icon_appearance(&prefs);
        settings
    }

    fn set_icon_appearance(&mut self, prefs: &Appearance) {
        self.canvas.label_style = prefs.label_style;
        self.images.set_badges(prefs.badges);
        self.checkboxes = prefs.checkboxes;
        self.desktop.set_checkboxes(prefs.checkboxes);
    }
}

impl Surface {
    pub(super) fn tray_settings(&self) {
        if self.mode.get() == Mode::Settings {
            // Re-selecting Settings raises the existing editor. The tray
            // owner remains enabled so that Exit is always available.
            unsafe {
                if let Ok(hwnd) = GetWindow(self.dialog_owner(), GW_ENABLEDPOPUP)
                    && hwnd != self.dialog_owner()
                {
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            return;
        }
        if self.controller.active() || self.state.borrow().press.is_some() {
            return;
        }
        let revision = self.state.borrow().revision;
        self.perform(Mode::Settings, || self.show_settings(revision));
    }

    pub(super) fn show_settings(&self, revision: u64) -> AppResult<()> {
        self.check_operation(revision)?;
        let mut current = self.settings.current();
        current.mode = self.menu_mode.get();
        let previous = self.mode.replace(Mode::Settings);
        self.state.borrow_mut().settings_open = true;
        let answer = self.settings.edit(self.dialog_owner(), &current);
        self.state.borrow_mut().settings_open = false;
        self.mode.set(previous);
        if !self.closed.get()
            && let Some(next) = answer?
            && next != current
        {
            self.check_operation(revision)?;
            self.apply_settings(&current, next)?;
        }
        Ok(())
    }

    fn apply_settings(&self, current: &Appearance, next: Appearance) -> AppResult<()> {
        let mut staged = None;
        if next.size != current.size {
            let mut desktop = self.state.borrow().desktop.clone();
            if desktop.set_icon_size(next.size)? {
                staged = Some(desktop);
            }
        }
        self.settings.commit(next.clone())?;
        self.menu_mode.set(next.mode);
        {
            let mut state = self.state.borrow_mut();
            if let Some(desktop) = staged {
                state.desktop = desktop;
                self.files.clear_history();
            }
            state.set_icon_appearance(&next);
        }
        self.redraw();
        self.sync_access();
        Ok(())
    }

    pub(super) fn set_menu_mode(&self, mode: menu::Mode) -> AppResult<()> {
        if self.menu_mode.get() != mode {
            self.settings.commit(Appearance {
                mode,
                ..self.settings.current()
            })?;
            self.menu_mode.set(mode);
        }
        Ok(())
    }

    // Zoom, Reset and Undo/Redo are also size selectors. A sort, drag or
    // folder rescan must never trigger a write to desktop preferences.
    pub(super) fn apply_arrangement(&self, action: LayoutAction) -> AppResult<bool> {
        use LayoutAction::*;
        if !matches!(action, Size(_) | Reset | Undo | Redo) {
            return self.state.borrow_mut().desktop.apply(action);
        }
        let mut desktop = self.state.borrow().desktop.clone();
        let before = desktop.icon_size();
        let changed = desktop.apply(action)?;
        if desktop.icon_size() != before {
            self.settings.commit(Appearance {
                size: desktop.icon_size(),
                ..self.settings.current()
            })?;
        }
        self.state.borrow_mut().desktop = desktop;
        Ok(changed)
    }
}
