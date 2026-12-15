//! The tray, menu and keyboard all commit the same effective view. The
//! desktop model is staged before saving: a capacity or storage error cannot
//! leave a partly applied theme, new undo step or stale image cache.
use super::*;
use crate::settings::{Design, Preferences as Appearance, Session};

#[cfg(test)]
mod icon_tests;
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
    pub(super) fn start_settings(&mut self, daily: bool) -> AppResult<Session> {
        let settings = Session::new(daily, self.checkboxes);
        if !daily {
            settings.start_view(menu::Mode::Native, self.desktop.icon_size());
            // Keep the supplied layout, but render the same theme as the editor.
            self.set_design(settings.current().design);
            return Ok(settings);
        }
        if !cfg!(test)
            && !crate::check::isolated()
            && std::env::var_os("ICON_LAYER_TEST_ROOT").is_none()
        {
            self.images.use_custom_icons(crate::fixture::local_data());
        }
        self.restore_appearance(&settings)?;
        Ok(settings)
    }

    fn restore_appearance(&mut self, settings: &Session) -> AppResult<()> {
        let prefs = settings.current();
        start_size(&mut self.desktop, settings, &prefs);
        self.layout.apply_labels(
            &self.items,
            &mut self.desktop,
            &prefs.label_font,
            prefs.show_labels,
        )?;
        self.set_appearance(&prefs);
        Ok(())
    }

    fn set_appearance(&mut self, prefs: &Appearance) {
        self.canvas.label_style = prefs.label_style;
        self.images.set_badges(prefs.badges);
        self.checkboxes = prefs.checkboxes;
        self.desktop.set_checkboxes(prefs.checkboxes);
        self.set_design(prefs.design);
    }

    fn set_design(&mut self, design: Design) {
        if self.desktop.board.design() != design {
            self.desktop.board.set_design(design);
            self.desktop.sync_board();
        }
    }
}

impl Surface {
    pub(super) fn customize_icon(&self, revision: u64) -> AppResult<()> {
        use crate::icon::editor;
        self.check_operation(revision)?;
        let (id, target, title, mut anchor, dpi, full, current, custom, design) = {
            let s = self.state.borrow();
            let mut selection = s.desktop.selection();
            let id = selection
                .next()
                .filter(|_| selection.next().is_none())
                .ok_or("请只选择一个项目")?;
            let frame = s.desktop.icon_frame(id);
            let (full, art) = s.images.preview_icon(id)?;
            let title = match full {
                Some(true) => format!("{}（有内容）", s.items[id].name),
                Some(false) => format!("{}（空）", s.items[id].name),
                None => s.items[id].name.clone(),
            };
            let anchor = POINT {
                x: (frame.icon.left + frame.icon.right) / 2 - s.layout.bounds.left,
                y: (frame.icon.top + frame.icon.bottom) / 2 - s.layout.bounds.top,
            };
            let custom = art.is_some();
            let current = art.unwrap_or_else(|| s.images.peek(id, frame.image_size).clone());
            (
                id,
                s.bind(id),
                title,
                anchor,
                s.desktop.screen(id).physical_dpi,
                full,
                current,
                custom,
                s.desktop.board.design(),
            )
        };
        target.validate()?;
        let cleanup = {
            let s = self.state.borrow();
            s.images.icon_cleanup().map(|plan| (plan, s.source.clone()))
        };
        let cleanup =
            cleanup.and_then(|(plan, source)| plan.review(&source).map(|plan| (plan, source)));
        unsafe { ClientToScreen(self.hwnd, &mut anchor) }
            .ok()
            .map_err(error)?;
        self.check_operation(revision)?;
        let previous = self.mode.replace(Mode::Settings);
        self.state.borrow_mut().settings_open = true;
        let answer = editor::edit(
            self.dialog_owner(),
            anchor,
            dpi,
            &title,
            &current,
            editor::Options {
                design,
                custom,
                count: cleanup.as_ref().map_or(0, |(plan, _)| plan.count()),
                prepare: &|change| {
                    let s = self.state.borrow();
                    if !s.desktop.selection().eq([id]) || s.bind(id) != target {
                        return Err("项目已改变，请重新选择".into());
                    }
                    s.images.prepare_icon(id, full, change)
                },
            },
            &|| {
                // settings_open deliberately makes OLE can_commit() false.
                // The full guard is rechecked after the modal loop unwinds.
                if self.closed.get() || self.state.borrow().revision != revision {
                    return Err("窗口或屏幕已改变，已取消操作".into());
                }
                Ok(())
            },
        )
        .and_then(|answer| {
            let Some((pending, clean)) = answer else {
                return Ok(None);
            };
            let verified = if clean {
                let (plan, source) = cleanup.ok_or("没有可清理的图标")?;
                let verified = plan.confirm(&source)?;
                if source.origin_changed(&self.state.borrow().source) {
                    return Err("桌面已改变，请刷新后重试".into());
                }
                Some(verified)
            } else {
                None
            };
            Ok(Some((pending, verified)))
        });
        self.state.borrow_mut().settings_open = false;
        self.mode.set(previous);
        if self.closed.get() {
            return Ok(());
        }
        let Some((pending, cleanup)) = answer? else {
            return Ok(());
        };
        target.validate()?;
        if full.is_some() && shell::recycle::occupied() != full {
            return Err("回收站状态已改变，请刷新后重试".into());
        }
        self.check_operation(revision)?;
        {
            let mut state = self.state.borrow_mut();
            if !state.desktop.selection().eq([id]) || state.bind(id) != target {
                return Err("项目已改变，请重新选择".into());
            }
            state.images.apply_icon(id, full, pending, cleanup)?;
        }
        self.redraw();
        Ok(())
    }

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
        let resize = next.size != current.size;
        let relabel =
            next.label_font != current.label_font || next.show_labels != current.show_labels;
        let mut staged = None;
        if resize || relabel {
            let state = self.state.borrow();
            let mut desktop = state.desktop.clone();
            let resized = resize && desktop.set_icon_size(next.size)?;
            if relabel {
                state.layout.apply_labels(
                    &state.items,
                    &mut desktop,
                    &next.label_font,
                    next.show_labels,
                )?;
            }
            staged = Some((desktop, resized));
        }
        self.settings.commit(next.clone())?;
        self.menu_mode.set(next.mode);
        {
            let mut state = self.state.borrow_mut();
            if let Some((desktop, resized)) = staged {
                state.desktop = desktop;
                // Label changes are presentation only, not a layout action.
                if resized {
                    self.files.clear_history();
                }
            }
            state.set_appearance(&next);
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
