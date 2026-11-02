use super::*;

pub(super) fn start(window: HWND, cell: &RefCell<State>) {
    let result = (|| -> Result<(), String> {
        let (target, identity, initial, directory) = {
            let state = cell.try_borrow().map_err(|_| "视图正在更新")?;
            if state.app.synthetic {
                return Ok(());
            }
            if state.pending_rename.is_some() {
                return Err("重命名正在处理，请稍候".into());
            }
            let selection = input::selection(&state)?;
            if selection.targets.len() != 1 {
                return Err("请仅选择一个真实文件或目录进行重命名".into());
            }
            let target = selection.targets[0].clone();
            let item = state
                .app
                .items
                .iter()
                .find(|i| i.target == target)
                .ok_or("请在选中项目所在视图重命名")?;
            let path = target.file_path().ok_or("系统虚拟项目暂不支持重命名")?;
            let initial = path
                .file_name()
                .ok_or("不能重命名根目录")?
                .to_str()
                .ok_or("名称不是有效 Unicode")?
                .to_owned();
            (
                target,
                item.metadata.identity.clone(),
                initial,
                item.kind == crate::domain::catalog::ItemKind::Folder,
            )
        };
        // Native Unicode edit control supplies IME composition; no application
        // borrow is held while its nested dialog loop dispatches file updates.
        let (name, return_focus) = crate::platform::windows::dialog::filename(&initial, directory)
            .map_err(|e| e.to_string())?;
        let origin_alive = cell
            .try_borrow()
            .is_ok_and(|state| state.shown && state.owns_surface(window));
        if return_focus && origin_alive {
            // SetFocus dispatches synchronously; hold no State borrow here.
            unsafe {
                SetFocus(window);
            }
        }
        let Some(name) = name else {
            return Ok(());
        };
        crate::domain::filename::validate(&name)?;
        if name == initial {
            return Ok(());
        }
        let mut state = cell.try_borrow_mut().map_err(|_| "视图正在更新")?;
        if !state.owns_surface(window)
            || !state.shown
            || !state
                .app
                .items
                .iter()
                .any(|i| i.target == target && i.metadata.identity == identity)
        {
            return Err("编辑期间项目或视图已变化，未提交重命名".into());
        }
        state
            .shell
            .as_ref()
            .ok_or("Shell 服务不可用")?
            .rename(target.clone(), name)?;
        if state.workspace.is_none() {
            state.pending_rename = Some((target, directory));
        }
        Ok(())
    })();
    if let Err(error) = result {
        if let Ok(mut state) = cell.try_borrow_mut() {
            state.app.status = error;
            state.redraw();
        }
    }
}

impl State {
    pub(super) fn apply_preview_snapshots(
        &mut self,
        snapshots: Vec<crate::domain::catalog::DirectorySnapshot>,
    ) {
        let changes = self.preview_identities.update(&snapshots);
        let error = self.retarget_preview_changes(&changes).err();
        self.app
            .apply_snapshots(snapshots, &self.config, self.classify);
        if let Some(error) = error {
            self.app.status = format!("外部重命名布局更新失败：{error}");
        }
    }
    pub(super) fn take_preview_update(
        &self,
    ) -> Option<crate::infrastructure::watch::CatalogUpdate> {
        // The feed retains only its latest scan while the rename is in flight.
        if self.pending_rename.is_some() {
            return None;
        }
        self.feed.as_ref().and_then(|feed| feed.take_latest())
    }
    pub(super) fn finish_preview_rename(
        &mut self,
        target: &ItemTarget,
        result: Result<ItemTarget, String>,
    ) {
        let pending = self.pending_rename.take();
        if let Some((expected, directory)) = pending {
            if &expected != target {
                self.pending_rename = Some((expected, directory));
                return;
            }
            match result {
                Ok(destination) => {
                    if let Err(error) = self.retarget_preview(target, &destination, directory) {
                        self.app.status = format!("文件已重命名，但布局更新失败：{error}");
                    }
                }
                Err(error) => self.app.status = format!("重命名失败：{error}"),
            }
        } else if let Err(error) = result {
            self.app.status = format!("重命名失败：{error}");
        }
        if let Some(feed) = &self.feed {
            // Discard any snapshot taken while the operation was in flight,
            // including a transient absence. Request a complete post-operation scan.
            let _ = feed.take_latest();
            feed.refresh();
        }
    }
    fn retarget_preview(
        &mut self,
        from: &ItemTarget,
        to: &ItemTarget,
        directory: bool,
    ) -> Result<(), String> {
        if from == to {
            return Ok(());
        }
        let changes = crate::domain::path_changes::PathChanges(vec![
            crate::domain::path_changes::PathChange {
                from: from.file_path().ok_or("原项目不是文件")?.to_owned(),
                to: to.file_path().ok_or("新项目不是文件")?.to_owned(),
                directory,
            },
        ]);
        self.retarget_preview_changes(&changes)
    }
    fn retarget_preview_changes(
        &mut self,
        changes: &crate::domain::path_changes::PathChanges,
    ) -> Result<(), String> {
        if changes.is_empty() {
            return Ok(());
        }
        let mut config = self.config.clone();
        config
            .presentation
            .insert(config.fallback, self.app.presentation.clone());
        changes.config(&mut config)?;
        if self.preview_undo.retarget_files(changes).is_err()
            || self.preview_redo.retarget_files(changes).is_err()
        {
            self.preview_undo.clear();
            self.preview_redo.clear();
        }
        self.cancel_gesture();
        for item in &mut self.app.items {
            changes.item(item);
        }
        self.app.focused = self
            .app
            .focused
            .as_ref()
            .map(|target| changes.target(target));
        self.app.presentation = config.presentation[&config.fallback].clone();
        self.config = config;
        self.invalidate_icons();
        self.schedule_save();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::ports::FileCatalog;
    use crate::domain::desktop_surface::{DesktopPosition, DesktopSurface};
    use std::time::{Duration, Instant};

    #[test]
    fn real_preview_rename_keeps_grid_or_free_coordinates_focus_and_selection_after_rescan() {
        for (grid, external) in [(false, false), (true, false), (false, true), (true, true)] {
            let root = std::env::current_dir()
                .unwrap()
                .join("test/output/preview-rename")
                .join(format!(
                    "{}-{}-{grid}-{external}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
            std::fs::create_dir_all(&root).unwrap();
            let old = root.join("原名称.txt");
            let new = root.join("中文更新.txt");
            std::fs::write(&old, b"preview bytes").unwrap();
            let mut state = State::new(
                BoxSession::preview("test".into()),
                null_mut(),
                Config::default(),
                false,
            );
            let snapshot = super::super::super::catalog::WindowsCatalog.scan(&root);
            state.apply_preview_snapshots(vec![snapshot]);
            state.app.select(0, false);
            state.app.presentation.view = crate::domain::presentation::ViewMode::MediumIcons;
            let position = DesktopPosition {
                target: old.clone().into(),
                x: 160,
                y: 84,
            };
            if grid {
                state.app.desktop_preview = true;
                state.app.presentation.desktop = Some(DesktopSurface {
                    positions: vec![position],
                });
            } else {
                state.app.presentation.free.enabled = true;
                state.app.presentation.free.positions = vec![position];
            }
            let moved = vec![DesktopPosition {
                target: old.clone().into(),
                x: 320,
                y: 84,
            }];
            let edit = if grid {
                crate::application::workspace::DisplayEdit::DesktopPositions {
                    expected: state.app.presentation.desktop.clone().unwrap(),
                    positions: moved,
                }
            } else {
                crate::application::workspace::DisplayEdit::Place {
                    expected: state.app.presentation.free.clone(),
                    positions: moved,
                }
            };
            state.commit_preview_positions(edit).unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            state.feed = Some(
                CatalogFeed::start_with_catalog(
                    vec![root.clone()],
                    super::super::super::catalog::WindowsCatalog,
                    move || {
                        let _ = send.send(());
                    },
                )
                .unwrap(),
            );
            receive.recv_timeout(Duration::from_secs(5)).unwrap();
            let _ = state.take_preview_update();
            if external {
                std::fs::rename(&old, &new).unwrap();
                state.feed.as_ref().unwrap().refresh();
            } else {
                state.pending_rename = Some((old.clone().into(), false));
                assert!(state.take_preview_update().is_none());
                let mut backend = shell::WindowsShell::create().unwrap();
                let destination = backend.rename(&old.clone().into(), "中文更新.txt").unwrap();
                state.finish_preview_rename(&old.clone().into(), Ok(destination));
            }
            assert!(state.pending_rename.is_none());
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                assert!(Instant::now() < deadline);
                if let Some(update) = state.take_preview_update() {
                    let renamed = update.snapshots.iter().any(|s| {
                        s.items
                            .iter()
                            .any(|i| i.target.file_path() == Some(new.as_path()))
                    });
                    state.apply_preview_snapshots(update.snapshots);
                    if renamed {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(state.app.selected, vec![0]);
            assert_eq!(state.app.selection_anchor, Some(0));
            assert_eq!(state.app.focused, Some(new.clone().into()));
            let positions = if grid {
                &state.app.presentation.desktop.as_ref().unwrap().positions
            } else {
                &state.app.presentation.free.positions
            };
            assert_eq!(positions.len(), 1);
            assert_eq!((positions[0].x, positions[0].y), (320, 84));
            assert_eq!(positions[0].target.file_path(), Some(new.as_path()));
            assert_eq!(
                state.config.presentation[&state.config.fallback],
                state.app.presentation
            );
            assert_eq!(std::fs::read(&new).unwrap(), b"preview bytes");
            state.restore_preview_positions(false).unwrap();
            let restored = if grid {
                &state.app.presentation.desktop.as_ref().unwrap().positions
            } else {
                &state.app.presentation.free.positions
            };
            assert_eq!((restored[0].x, restored[0].y), (160, 84));
            assert_eq!(restored[0].target.file_path(), Some(new.as_path()));
            state.restore_preview_positions(true).unwrap();
            assert_eq!(std::fs::read(&new).unwrap(), b"preview bytes");
            assert!(!old.exists());
        }
    }

    #[test]
    fn unrelated_outcome_cannot_release_pending_rename_and_failure_preserves_view() {
        let mut state = State::new(BoxSession::default(), null_mut(), Config::default(), false);
        let target = state.app.items[0].target.clone();
        state.app.select(0, false);
        state.pending_rename = Some((target.clone(), false));
        state.finish_preview_rename(
            &ItemTarget::Shell("different".into()),
            Err("failure".into()),
        );
        assert!(state.pending_rename.is_some());
        state.finish_preview_rename(&target, Err("conflict".into()));
        assert!(state.pending_rename.is_none());
        assert_eq!(state.app.items[0].target, target);
        assert_eq!(state.app.selected, vec![0]);
        assert_eq!(state.app.focused, Some(target));
        assert!(state.app.status.contains("conflict"));
    }
}
