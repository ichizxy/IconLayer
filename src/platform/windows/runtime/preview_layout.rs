use super::*;
use crate::application::{history::UndoStep, workspace::DisplayEdit};

pub(super) unsafe fn key(window: HWND, key: usize, flags: LPARAM, cell: &RefCell<State>) -> bool {
    unsafe {
        if GetFocus() != window
            || GetKeyState(VK_CONTROL as i32) >= 0
            || GetKeyState(VK_MENU as i32) < 0
        {
            return false;
        }
        let shift = GetKeyState(VK_SHIFT as i32) < 0;
        if key != b'Z' as usize && (key != b'Y' as usize || shift) {
            return false;
        }
        let Ok(mut state) = cell.try_borrow_mut() else {
            return true;
        };
        if state.workspace.is_some() {
            return false;
        }
        if flags & (1 << 30) != 0 || !state.shown || state.app.layout.collapsed {
            return true;
        }
        state.cancel_gesture();
        let redo = key == b'Y' as usize || shift;
        if let Err(error) = state.restore_preview_positions(redo) {
            state.app.status = error;
        }
        state.redraw();
        true
    }
}

impl State {
    fn preview_position_config(&self) -> Config {
        // History owns only layout fields, not a copy of unrelated project state.
        let mut config = Config::default();
        let presentation = crate::domain::presentation::BoxPresentation {
            free: self.app.presentation.free.clone(),
            desktop: self.app.presentation.desktop.clone(),
            ..Default::default()
        };
        config.presentation.insert(config.fallback, presentation);
        config
    }
    pub(super) fn commit_preview_positions(&mut self, edit: DisplayEdit) -> Result<(), String> {
        if self.pending_rename.is_some() || self.app.presentation.locked {
            return Err("项目正在重命名或布局已锁定".into());
        }
        let visible: BTreeSet<_> = self.app.items.iter().map(|i| &i.target).collect();
        let before = self.preview_position_config();
        match edit {
            DisplayEdit::Place {
                expected,
                positions,
            } => {
                if !self.app.presentation.free_active()
                    || self.app.presentation.free != expected
                    || positions.is_empty()
                    || positions.iter().any(|p| !visible.contains(&p.target))
                {
                    return Err("布局已改变，未提交旧拖动".into());
                }
                self.app.presentation.free.place(positions)?;
            }
            DisplayEdit::DesktopPositions {
                expected,
                positions,
            } => {
                if self.app.presentation.desktop.as_ref() != Some(&expected)
                    || positions.iter().any(|p| !visible.contains(&p.target))
                {
                    return Err("桌面布局已改变，未提交旧拖动".into());
                }
                self.app.presentation.desktop =
                    Some(crate::domain::desktop_surface::DesktopSurface { positions });
            }
            _ => return Err("不支持的独立布局编辑".into()),
        }
        let after = self.preview_position_config();
        let result = if before.presentation != after.presentation {
            self.preview_redo.clear();
            self.preview_undo
                .record_organization(before, Default::default(), &after)
                .map(|_| ())
        } else {
            Ok(())
        };
        self.schedule_save();
        result
    }
    pub(super) fn restore_preview_positions(&mut self, redo: bool) -> Result<(), String> {
        if self.pending_rename.is_some() {
            return Err("重命名正在处理，请稍后撤销布局".into());
        }
        let step = if redo {
            self.preview_redo.latest()?
        } else {
            self.preview_undo.latest()?
        };
        let Some(UndoStep::Organization { config, .. }) = step else {
            return Err("没有可撤销或重做的项目位置变化".into());
        };
        let presentation = config
            .presentation
            .get(&config.fallback)
            .ok_or("布局历史缺少快照")?;
        let current = self.preview_position_config();
        // Record the inverse before consuming the source entry. On capacity
        // failure the view and source history remain unchanged.
        if redo {
            self.preview_undo
                .record_organization(current, Default::default(), &config)?;
            self.preview_redo.accept_undo();
        } else {
            self.preview_redo
                .record_organization(current, Default::default(), &config)?;
            self.preview_undo.accept_undo();
        }
        self.app.presentation.free = presentation.free.clone();
        self.app.presentation.desktop = presentation.desktop.clone();
        self.config
            .presentation
            .insert(self.config.fallback, self.app.presentation.clone());
        self.schedule_save();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        desktop_surface::{DesktopPosition, DesktopSurface},
        presentation::ViewMode,
    };
    fn fixture(grid: bool) -> State {
        let mut state = State::new(BoxSession::default(), null_mut(), Config::default(), false);
        state.app.items.truncate(1);
        state.app.items[0].target = std::env::current_dir()
            .unwrap()
            .join("test/output/layout-only.txt")
            .into();
        state.app.presentation.view = ViewMode::MediumIcons;
        state.app.desktop_preview = grid;
        let position = DesktopPosition {
            target: state.app.items[0].target.clone(),
            x: 0,
            y: 0,
        };
        if grid {
            state.app.presentation.desktop = Some(DesktopSurface {
                positions: vec![position],
            });
        } else {
            state.app.presentation.free.enabled = true;
            state.app.presentation.free.positions = vec![position];
        }
        state.app.select(0, false);
        state
    }
    fn edit(state: &State, x: i32) -> DisplayEdit {
        let positions = vec![DesktopPosition {
            target: state.app.items[0].target.clone(),
            x,
            y: 0,
        }];
        if state.app.desktop_preview {
            DisplayEdit::DesktopPositions {
                expected: state.app.presentation.desktop.clone().unwrap(),
                positions,
            }
        } else {
            DisplayEdit::Place {
                expected: state.app.presentation.free.clone(),
                positions,
            }
        }
    }
    #[test]
    fn preview_position_undo_redo_preserves_selection_and_new_edit_clears_redo() {
        for grid in [false, true] {
            let mut state = fixture(grid);
            let initial = state.app.presentation.clone();
            state.commit_preview_positions(edit(&state, 160)).unwrap();
            let moved = state.app.presentation.clone();
            state.restore_preview_positions(false).unwrap();
            assert_eq!(state.app.presentation, initial);
            assert_eq!(state.app.selected, vec![0]);
            assert_eq!(state.app.focused, Some(state.app.items[0].target.clone()));
            state.restore_preview_positions(true).unwrap();
            assert_eq!(state.app.presentation, moved);
            state.restore_preview_positions(false).unwrap();
            state.commit_preview_positions(edit(&state, 240)).unwrap();
            assert!(state.restore_preview_positions(true).is_err());
            state.restore_preview_positions(false).unwrap();
            assert_eq!(state.app.presentation, initial);
            assert!(state.restore_preview_positions(false).is_err());
        }
    }
    #[test]
    fn stale_or_pending_edits_do_not_consume_preview_history() {
        for grid in [false, true] {
            let mut state = fixture(grid);
            let stale = edit(&state, 80);
            state.commit_preview_positions(edit(&state, 160)).unwrap();
            let moved = state.app.presentation.clone();
            assert!(state.commit_preview_positions(stale).is_err());
            state.pending_rename = Some((state.app.items[0].target.clone(), false));
            assert!(state.restore_preview_positions(false).is_err());
            assert_eq!(state.preview_undo.len(), 1);
            assert_eq!(state.app.presentation, moved);
            state.pending_rename = None;
            state.restore_preview_positions(false).unwrap();
        }
    }
}
