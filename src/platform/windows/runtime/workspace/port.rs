use super::*;

impl Port {
    pub fn layout_neighbors(&self, current: GroupId) -> Vec<Rect> {
        let Some(manager) = self.manager.upgrade() else {
            return Vec::new();
        };
        let Ok(manager) = manager.try_borrow() else {
            return Vec::new();
        };
        manager
            .boxes
            .iter()
            .filter(|(id, _)| **id != current)
            .filter_map(|(_, cell)| {
                let state = cell.try_borrow().ok()?;
                if !state.shown {
                    return None;
                }
                let mut rect = state.app.layout.rect;
                rect.height = state.view.height(&state.app);
                Some(rect)
            })
            .collect()
    }
    pub fn controller(&self) -> HWND {
        self.controller
    }
    pub fn raise_boxes(&self) {
        if let Some(cell) = self.manager.upgrade() {
            if let Ok(manager) = cell.try_borrow() {
                if let Err(error) = manager.restack() {
                    manager.report(&error.to_string());
                }
            }
        }
    }
    /// Selection ownership follows pointer modifiers, independently of keyboard
    /// focus changes and without a global input hook.
    /// Caller releases its State borrow before entering this method.
    pub fn claim_selection(&self, id: GroupId, extend: bool) -> bool {
        let Some(manager) = self.manager.upgrade() else {
            return false;
        };
        let peers: Vec<_> = {
            let Ok(manager) = manager.try_borrow() else {
                return false;
            };
            if !manager.boxes.contains_key(&id) {
                return false;
            }
            if extend {
                return true;
            }
            manager
                .boxes
                .iter()
                .filter(|(other, _)| **other != id)
                .map(|(_, cell)| cell.clone())
                .collect()
        };
        // Validate every peer before changing any selection. A nested callback
        // during reconciliation must not leave a partially transferred selection.
        let Ok(mut states) = peers
            .iter()
            .map(|cell| cell.try_borrow_mut())
            .collect::<Result<Vec<_>, _>>()
        else {
            return false;
        };
        let mut changed = Vec::new();
        for (index, state) in states.iter_mut().enumerate() {
            if !state.app.selected.is_empty() || state.app.selection_box.is_some() {
                state.app.selected.clear();
                state.app.selection_box = None;
                changed.push(index);
            }
            state.app.selection_anchor = None;
            state.marquee = None;
            state.pending_item_drag = None;
        }
        // Native painting may reenter callbacks. Hold neither Manager nor the
        // other boxes' State borrows while repainting the changed surfaces.
        drop(states);
        for index in changed {
            peers[index].borrow_mut().redraw();
        }
        true
    }
    /// The caller owns the active box borrow, so supply its current selection.
    /// Other selected boxes contribute to a single deduplicated drag/menu set.
    pub fn selection(&self, active: GroupId, local: Vec<ItemTarget>) -> Result<Selection, String> {
        let manager = self.manager.upgrade().ok_or("工作区已关闭")?;
        let manager = manager.try_borrow().map_err(|_| "工作区正在更新，请重试")?;
        let mut targets = Vec::new();
        let mut seen = BTreeSet::new();
        let mut classification_only = true;
        for (id, cell) in &manager.boxes {
            let selected = if *id == active {
                local.clone()
            } else {
                let state = cell.try_borrow().map_err(|_| "选中状态正在更新，请重试")?;
                state
                    .app
                    .selected
                    .iter()
                    .filter_map(|i| state.app.items.get(*i))
                    .map(|i| i.target.clone())
                    .collect()
            };
            if !selected.is_empty() && !manager.model.config().is_classification(*id) {
                classification_only = false;
            }
            targets.extend(
                selected
                    .into_iter()
                    .filter(|target| seen.insert(target.clone())),
            );
        }
        Ok(Selection {
            targets,
            classification_only,
        })
    }
    pub fn send(&self, action: Action) {
        let mut queue = self.queue.borrow_mut();
        if let (Action::Layout(id, _), Some(Action::Layout(other, _))) = (&action, queue.back()) {
            if id == other {
                queue.pop_back();
            }
        }
        queue.push_back(action);
        // UI-thread-only port, owned windows are dropped before the controller.
        unsafe {
            PostMessageW(self.controller, ACTION_READY, 0, 0);
        }
    }
    pub fn targets(&self) -> Vec<(GroupId, String)> {
        self.targets.borrow().clone()
    }
    pub fn map_drop(&self, items: &[ItemTarget], target: GroupId) -> Result<(), String> {
        self.map_drop_at(items, target, None, false)
    }
    pub fn map_drop_at(
        &self,
        items: &[ItemTarget],
        target: GroupId,
        before_item: Option<ItemTarget>,
        reorder_only: bool,
    ) -> Result<(), String> {
        let manager = self.manager.upgrade().ok_or("工作区已关闭")?;
        let mut manager = manager
            .try_borrow_mut()
            .map_err(|_| "工作区正在更新，请重试")?;
        if manager.dialog_active {
            return Err("请先关闭设置对话框".into());
        }
        manager.finish_selection()?;
        let before = manager.model.config().clone();
        let selected = manager.selection_snapshot()?;
        manager.capture_layouts()?;
        // Commit the validated model synchronously before reporting OLE LINK.
        if reorder_only {
            if self.internal_drag(target).as_deref() != Some(items) {
                return Err("内部排序会话已结束".into());
            }
            manager.model.edit_display(
                target,
                crate::application::workspace::DisplayEdit::Reorder {
                    targets: items.to_vec(),
                    before: before_item,
                },
            )?;
        } else {
            manager.model.map_drop_before(items, target, before_item)?;
        }
        manager.record_organization(before, selected);
        if let Some(feed) = &manager.feed {
            feed.set_roots(manager.model.scan_roots().into_iter().collect());
        }
        if let Err(error) = manager.sync_boxes(false) {
            manager.report(&error.to_string());
        }
        manager.save();
        Ok(())
    }
}
