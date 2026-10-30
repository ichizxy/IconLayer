use super::*;

/// UI-thread scoped marker for our own OLE source. Filesystem paths alone cannot
/// prove a same-directory internal reorder; external drops retain copy/move rules.
pub(in crate::platform::windows::runtime) struct DragScope(
    pub(super) Port,
    pub(super) Option<crate::application::folder_drag::FolderTicket>,
);
impl Drop for DragScope {
    fn drop(&mut self) {
        let had_source = {
            let mut source = self.0.drag_source.borrow_mut();
            let matches=self.1.is_none_or(|ticket|matches!(source.as_ref(),Some(DragSource::Folder {ticket:current,..}) if *current==ticket));
            matches && source.take().is_some()
        };
        if had_source {
            if let Some(notify) = &self.0.catalog_ready {
                notify();
            }
        }
    }
}
impl Port {
    pub fn native_desktop_drag(&self) -> bool {
        let Some(targets) = self.active_drag() else {
            return false;
        };
        self.manager.upgrade().is_some_and(|cell| {
            cell.try_borrow().is_ok_and(|manager| {
                // Test-directory workspaces only exercise our drop protocol;
                // they must never reposition or create real desktop files.
                !manager.include_shell
                    || targets
                        .iter()
                        .all(|t| manager.model.belongs_to_native_desktop(t))
            })
        })
    }
    pub fn begin_drag(&self, group: GroupId, targets: Vec<ItemTarget>) -> DragScope {
        self.begin_drag_from(Some(group), targets)
    }
    pub fn begin_drag_from(&self, group: Option<GroupId>, targets: Vec<ItemTarget>) -> DragScope {
        *self.drag_source.borrow_mut() = Some(DragSource::Items { group, targets });
        DragScope(self.clone(), None)
    }
    pub fn active_drag(&self) -> Option<Vec<ItemTarget>> {
        self.drag_source
            .borrow()
            .as_ref()
            .and_then(|source| match source {
                DragSource::Items { targets, .. } => Some(targets.clone()),
                _ => None,
            })
    }
    pub fn internal_drag(&self, group: GroupId) -> Option<Vec<ItemTarget>> {
        self.drag_source
            .borrow()
            .as_ref()
            .and_then(|source| match source {
                DragSource::Items {
                    group: source,
                    targets,
                } if *source == Some(group) => Some(targets.clone()),
                _ => None,
            })
    }
    pub fn release_drop(&self, targets: &[ItemTarget], point: (i32, i32)) -> Result<(), String> {
        let active = self.active_drag().ok_or("桌面拖动会话已结束")?;
        if active.iter().collect::<BTreeSet<_>>() != targets.iter().collect::<BTreeSet<_>>() {
            return Err("拖放数据与原选择不一致".into());
        }
        let manager = self.manager.upgrade().ok_or("工作区已关闭")?;
        let mut manager = manager
            .try_borrow_mut()
            .map_err(|_| "工作区正在更新，请重试")?;
        if manager.dialog_active {
            return Err("请先关闭对话框".into());
        }
        let monitors = desktop::monitors();
        let monitor = monitors
            .iter()
            .find(|m| m.work.contains(point.0, point.1))
            .ok_or("请选择显示器的桌面工作区")?;
        manager.finish_selection()?;
        manager.capture_layouts()?;
        let before = manager.model.config().clone();
        let selected = manager.selection_snapshot()?;
        manager.model.release_to_desktop(targets, monitor, point)?;
        manager.record_organization(before, selected);
        if let Some(feed) = &manager.feed {
            feed.set_roots(manager.model.scan_roots().into_iter().collect());
        }
        manager.sync_boxes(false).map_err(|e| e.to_string())?;
        manager.save();
        if manager.include_shell {
            if let Some(shell) = &manager.shell {
                if let Err(error) = shell.position_desktop(targets.to_vec(), point) {
                    manager.report(&error);
                }
            }
        }
        Ok(())
    }
}
