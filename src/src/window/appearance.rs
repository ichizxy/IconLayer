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

fn start_layout(desktop: &mut Desktop, settings: &Session, prefs: &Appearance) -> AppResult<()> {
    let (size, spacing) = (prefs.size, prefs.grid_spacing);
    // Restore keeps an overfull pitch dormant so a later F5 or monitor
    // change can resume it. Interactive edits still use strict validation.
    if (size.is_some() || spacing.is_some()) && desktop.restore_icon_layout(size, spacing).is_err()
    {
        // Even the system grid could not fit that zoom. Keep the imported
        // image size without overwriting the user's stored choice.
        if size.is_some() && spacing.is_some() {
            let _ = desktop.restore_icon_layout(None, spacing);
        }
        settings.start_view_with_grid(prefs.mode, desktop.icon_size(), desktop.grid_spacing());
        eprintln!(r#"{{"settings":"icon_layout","fallback":"capacity"}}"#);
    }
    // The native import was checked pixel for pixel. Only the interactive
    // layer adopts the drag grid; supervised comparisons retain the import.
    desktop.align_grid()?;
    desktop.clear_history();
    Ok(())
}

impl State {
    pub(super) fn start_settings(&mut self, daily: bool) -> AppResult<Session> {
        let settings = Session::new(daily, self.checkboxes);
        if !daily {
            settings.start_view(menu::Mode::Native, self.desktop.icon_size());
            // Keep the supplied layout, but render the same theme as the editor.
            self.set_design(settings.current().mode.design());
            return Ok(settings);
        }
        if crate::session::personal() {
            self.images.use_custom_icons(crate::fixture::local_data());
        }
        self.restore_appearance(&settings)?;
        Ok(settings)
    }

    fn restore_appearance(&mut self, settings: &Session) -> AppResult<()> {
        let prefs = settings.current();
        start_layout(&mut self.desktop, settings, &prefs)?;
        self.apply_labels(&prefs)?;
        self.set_appearance(&prefs);
        Ok(())
    }

    pub(super) fn set_appearance(&mut self, prefs: &Appearance) {
        self.canvas.icons = std::sync::Arc::new(prefs.icons.clone());
        self.canvas.label_style = prefs.label_style;
        self.images.set_badges(prefs.badges);
        self.checkboxes = prefs.checkboxes;
        self.desktop.set_checkboxes(prefs.checkboxes);
        self.set_design(prefs.mode.design());
    }

    pub(super) fn set_design(&mut self, design: Design) {
        if self.desktop.board.design() != design {
            self.desktop.board.set_design(design);
            self.desktop.sync_board();
        }
    }
}

impl Surface {
    fn preview_grid(&self, revision: u64, draft: &Appearance) -> AppResult<()> {
        let animate = crate::animation::motion_enabled();
        let mut state = self.state.borrow_mut();
        if !state.settings_open
            || state.suspended
            || self.activity.closed()
            || state.revision != revision
        {
            return Err("窗口或屏幕已改变，已取消操作".into());
        }
        // Never reproject an earlier preview: dragging a control back to
        // its starting value must restore even a displaced icon exactly.
        let mut candidate = state.desktop.clone();
        if (candidate.icon_size(), candidate.grid_spacing()) != (draft.size, draft.grid_spacing)
            && candidate
                .set_icon_layout(draft.size, draft.grid_spacing)
                .is_err()
        {
            // A transiently overfull grid must not dismiss the editor.
            // Keep the last valid frame; OK checks the final choice again.
            return Ok(());
        }
        state.canvas.transition_grid(&candidate, animate);
        state.grid_preview = Some(candidate);
        drop(state);
        self.redraw();
        Ok(())
    }

    fn end_grid_preview(&self) {
        let mut state = self.state.borrow_mut();
        if state.grid_preview.take().is_some() {
            state.canvas.grid_motion = None;
            drop(state);
            self.redraw();
        }
    }

    // OLE sees only State. Mark the actual editor lifetime (not the outer
    // command) so its guard can be rechecked immediately after the dialog.
    pub(super) fn with_editor<T, E: From<&'static str>>(
        &self,
        edit: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        struct Editing<'a>(&'a RefCell<State>);
        impl Drop for Editing<'_> {
            fn drop(&mut self) {
                self.0.borrow_mut().settings_open = false;
            }
        }
        self.activity
            .quiet(Quiet::Editor, || {
                self.state.borrow_mut().settings_open = true;
                let _editing = Editing(&self.state);
                edit()
            })
            .ok_or("窗口或屏幕已改变，已取消操作")?
    }

    pub(super) fn customize_icon(&self, items: &[Bound], revision: u64) -> HostResult<()> {
        use crate::icon::editor;
        self.check_operation(revision)?;
        let [target] = items else {
            return Err("请只选择一个项目".into());
        };
        // The popup owns the target. Current selection can only veto the edit.
        let check_target = |state: &State, id| -> HostResult<()> {
            if !state.desktop.selection().eq([id]) || state.bind(id) != *target {
                return Err(HostError::StaleItem("项目已改变，请重新选择"));
            }
            Ok(())
        };
        let (id, title, mut anchor, dpi, full, current, custom, design) = {
            let s = self.state.borrow();
            let id = s
                .items()
                .iter()
                .position(|i| i.source == target.source)
                .ok_or(HostError::StaleItem("项目已改变，请重新选择"))?;
            check_target(&s, id)?;
            let frame = s.desktop.icon_frame(id);
            let (full, art) = s.images.preview_icon(id)?;
            let title = match full {
                Some(true) => format!("{}（有内容）", s.items()[id].name),
                Some(false) => format!("{}（空）", s.items()[id].name),
                None => s.items()[id].name.clone(),
            };
            let anchor = POINT {
                x: (frame.icon.left + frame.icon.right) / 2 - s.layout.bounds.left,
                y: (frame.icon.top + frame.icon.bottom) / 2 - s.layout.bounds.top,
            };
            let custom = art.is_some();
            let current = art.unwrap_or_else(|| s.images.peek(id, frame.image_size).clone());
            (
                id,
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
            s.images
                .icon_cleanup()
                .map(|plan| (plan, s.source().clone()))
        };
        let cleanup =
            cleanup.and_then(|(plan, source)| plan.review(&source).map(|plan| (plan, source)));
        unsafe { ClientToScreen(self.hwnd, &mut anchor) }
            .ok()
            .map_err(error)?;
        self.check_operation(revision)?;
        let answer = self.with_editor(|| {
            editor::edit(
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
                        check_target(&s, id)?;
                        s.images.prepare_icon(id, full, change).map_err(Into::into)
                    },
                },
                &|| {
                    // settings_open deliberately makes OLE can_commit() false.
                    // The full guard is rechecked after the modal loop unwinds.
                    if self.activity.closed() || self.state.borrow().revision != revision {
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
                    if source.origin_changed(self.state.borrow().source()) {
                        return Err("桌面已改变，请刷新后重试".into());
                    }
                    Some(verified)
                } else {
                    None
                };
                Ok(Some((pending, verified)))
            })
        });
        if self.activity.closed() {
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
            check_target(&state, id)?;
            state.images.apply_icon(id, full, pending, cleanup)?;
        }
        self.redraw();
        Ok(())
    }

    pub(super) fn tray_settings(&self) {
        if self.activity.closed() {
            return;
        }
        if self.activity.running(Mode::Settings) {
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
        if self.controller.active() || self.state.borrow().mouse().held() {
            return;
        }
        self.perform_action(crate::command::Action::Settings);
    }

    pub(super) fn show_settings(&self, revision: u64) -> AppResult<()> {
        self.check_operation(revision)?;
        let current = self.settings.current();
        let targets = crate::settings::IconTargets::from_desktop(&self.state.borrow().desktop);
        let archives = archives::Host::daily(self, revision);
        let answer = self.with_editor(|| {
            self.settings.edit_desktop_with_grid(
                self.dialog_owner(),
                &current,
                targets,
                archives
                    .as_ref()
                    .map(|a| a as &dyn crate::settings::Archives),
                &mut |draft| self.preview_grid(revision, draft),
            )
        });
        self.end_grid_preview();
        if !self.activity.closed()
            && let Some(next) = answer?
            && (next != current || self.settings.needs_migration())
        {
            self.check_operation(revision)?;
            self.apply_settings(&current, next)?;
        }
        Ok(())
    }

    fn apply_settings(&self, current: &Appearance, next: Appearance) -> AppResult<()> {
        let resize = next.size != current.size || next.grid_spacing != current.grid_spacing;
        let animate = resize && crate::animation::motion_enabled();
        let relabel =
            next.label_font != current.label_font || next.show_labels != current.show_labels;
        let mut staged = None;
        if resize || relabel {
            let state = self.state.borrow();
            let mut desktop = state.desktop.clone();
            let resized = resize && desktop.set_icon_layout(next.size, next.grid_spacing)?;
            if relabel {
                state.layout.apply_labels(
                    state.items(),
                    &mut desktop,
                    &next.label_font,
                    next.show_labels,
                )?;
            }
            staged = Some((desktop, resized));
        }
        self.settings.commit(next.clone())?;
        {
            let mut state = self.state.borrow_mut();
            if let Some((desktop, resized)) = staged {
                // Label changes are presentation only, not a layout action.
                if resized {
                    self.files.clear_history();
                    state.canvas.transition_grid(&desktop, animate);
                }
                state.desktop = desktop;
            }
            state.set_appearance(&next);
        }
        self.redraw();
        self.sync_access();
        Ok(())
    }

    // Zoom, Reset and Undo/Redo can change the stored pitch or size. A sort, drag or
    // folder rescan must never trigger a write to desktop preferences.
    pub(super) fn apply_arrangement(&self, action: LayoutAction) -> AppResult<bool> {
        use LayoutAction::*;
        if !matches!(action, Size(_) | Reset | Undo | Redo) {
            return self.state.borrow_mut().desktop.apply(action);
        }
        let mut desktop = self.state.borrow().desktop.clone();
        let before = (desktop.icon_size(), desktop.grid_spacing());
        let changed = desktop.apply(action)?;
        let resize = (desktop.icon_size(), desktop.grid_spacing()) != before;
        let animate = resize && crate::animation::motion_enabled();
        if resize {
            self.settings.commit(Appearance {
                size: desktop.icon_size(),
                grid_spacing: desktop.grid_spacing(),
                ..self.settings.current()
            })?;
        }
        let mut state = self.state.borrow_mut();
        if resize {
            state.canvas.transition_grid(&desktop, animate);
        }
        state.desktop = desktop;
        Ok(changed)
    }
}
