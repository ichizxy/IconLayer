use super::*;
use crate::application::history::{SelectedItems, SelectionSnapshot, UndoStep};

impl Manager {
    pub(super) fn selection_snapshot(&self) -> Result<SelectionSnapshot, String> {
        let mut snapshot = self.deferred_selection.clone();
        for (id, cell) in &self.boxes {
            let state = cell.try_borrow().map_err(|_| "选择状态正在更新")?;
            let targets: Vec<_> = state
                .app
                .selected
                .iter()
                .filter_map(|i| state.app.items.get(*i))
                .map(|i| i.target.clone())
                .collect();
            let anchor = state
                .app
                .selection_anchor
                .and_then(|i| state.app.items.get(i))
                .map(|i| i.target.clone());
            if !targets.is_empty() || anchor.is_some() {
                snapshot.insert(*id, SelectedItems { targets, anchor });
            }
        }
        Ok(snapshot)
    }
    fn restore_selection(&mut self, snapshot: &SelectionSnapshot) {
        self.deferred_selection = snapshot
            .iter()
            .filter(|(id, _)| self.model.directory_snapshot_pending(**id))
            .map(|(id, items)| (*id, items.clone()))
            .collect();
        for (id, cell) in &self.boxes {
            let mut state = cell.borrow_mut();
            state.cancel_free_move();
            state.pending_item_drag = None;
            state.marquee = None;
            state.app.selection_box = None;
            apply_selection(&mut state.app, snapshot.get(id));
            state.redraw();
        }
    }
    pub(super) fn restore_deferred_selection(&mut self) {
        self.deferred_selection.retain(|id, selected| {
            let Some(cell) = self.boxes.get(id) else {
                return false;
            };
            if self.model.directory_snapshot_pending(*id) {
                return true;
            }
            let mut state = cell.borrow_mut();
            apply_selection(&mut state.app, Some(selected));
            state.redraw();
            false
        });
    }
    pub(super) fn finish_selection(&mut self) -> Result<(), String> {
        if self.pending_selection.is_some() {
            // Take only after all snapshots succeeded; a nested callback can
            // retry at mouse-up without silently losing the unfinished gesture.
            let after = self.selection_snapshot()?;
            let before = self.pending_selection.take().unwrap();
            self.history.record_selection(before, &after)?;
        }
        Ok(())
    }
    pub(super) fn record_organization(&mut self, before: Config, selection: SelectionSnapshot) {
        if let Err(error) = self
            .history
            .record_organization(before, selection, self.model.config())
        {
            self.report(&error);
        }
    }
    pub(super) fn restore_layouts(&mut self) {
        for group in &self.model.config().groups {
            if let Some(cell) = self.boxes.get(&group.id) {
                let mut state = cell.borrow_mut();
                state.stop_scroll();
                state.drag = None;
                state.app.layout = group.layout.clone();
            }
        }
    }
    pub(super) fn undo(&mut self) -> Result<(), String> {
        self.finish_selection()?;
        let Some(step) = self.history.latest()? else {
            return Err("没有可撤销的整理操作或选择变化".into());
        };
        match step {
            UndoStep::Selection(snapshot) => self.restore_selection(&snapshot),
            UndoStep::Organization {
                mut config,
                selection,
            } => {
                let previous = self.model.clone();
                let previous_selection = self.selection_snapshot()?;
                let monitors = desktop::monitors();
                for group in &mut config.groups {
                    group.layout.recover(&monitors);
                }
                self.model.restore_organization(*config)?;
                self.restore_layouts();
                if let Err(error) = self.sync_boxes(false) {
                    self.model = previous;
                    self.restore_layouts();
                    let _ = self.sync_boxes(false);
                    self.restore_selection(&previous_selection);
                    return Err(error.to_string());
                }
                self.restore_selection(&selection);
                if let Some(feed) = &self.feed {
                    feed.set_roots(self.model.scan_roots().into_iter().collect());
                }
                self.save();
            }
        }
        self.history.accept_undo();
        Ok(())
    }
}

impl Port {
    pub fn begin_selection(&self) {
        if let Some(manager) = self.manager.upgrade() {
            if let Ok(mut manager) = manager.try_borrow_mut() {
                let result = (|| -> Result<(), String> {
                    manager.finish_selection()?;
                    manager.pending_selection = Some(manager.selection_snapshot()?);
                    // A new explicit gesture supersedes a delayed directory
                    // restoration; a later scan must not overwrite this choice.
                    manager.deferred_selection.clear();
                    Ok(())
                })();
                if let Err(error) = result {
                    eprintln!("{error}");
                }
            }
        }
    }
    pub fn finish_selection(&self) {
        if let Some(manager) = self.manager.upgrade() {
            if let Ok(mut manager) = manager.try_borrow_mut() {
                if let Err(error) = manager.finish_selection() {
                    eprintln!("{error}");
                }
            }
        }
    }
}

/// Lives outside the input State borrow, so completion can read all boxes after
/// the mouse handler returns. One marquee/drag gesture produces at most one step.
pub(in crate::platform::windows::runtime) struct SelectionGesture {
    port: Option<Port>,
    finish: bool,
}
impl SelectionGesture {
    pub fn new(cell: &RefCell<State>, message: u32, x: i32, y: i32) -> Self {
        let mut result = Self {
            port: None,
            finish: false,
        };
        if !matches!(
            message,
            WM_LBUTTONDOWN
                | WM_RBUTTONDOWN
                | WM_LBUTTONDBLCLK
                | WM_LBUTTONUP
                | WM_CANCELMODE
                | WM_CAPTURECHANGED
        ) {
            return result;
        }
        let Ok(state) = cell.try_borrow() else {
            return result;
        };
        let begin = matches!(message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONDBLCLK)
            && state.shown
            && state.view.interactive(&state.app, x, y);
        let finish = matches!(
            message,
            WM_LBUTTONUP | WM_RBUTTONDOWN | WM_LBUTTONDBLCLK | WM_CANCELMODE | WM_CAPTURECHANGED
        );
        if begin || finish {
            result.port = state.workspace.clone();
            result.finish = finish;
        }
        drop(state);
        if begin {
            if let Some(port) = &result.port {
                port.begin_selection();
            }
        }
        result
    }
}

fn apply_selection(app: &mut BoxSession, selected: Option<&SelectedItems>) {
    app.focused = selected.and_then(|s| s.anchor.clone().or_else(|| s.targets.last().cloned()));
    app.selected.clear();
    app.selection_anchor = None;
    if let Some(selected) = selected {
        app.selected = app
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| selected.targets.contains(&item.target))
            .map(|(i, _)| i)
            .collect();
        app.selection_anchor = selected
            .anchor
            .as_ref()
            .and_then(|anchor| app.items.iter().position(|i| &i.target == anchor));
    }
}
impl Drop for SelectionGesture {
    fn drop(&mut self) {
        if self.finish {
            if let Some(port) = &self.port {
                port.finish_selection();
            }
        }
    }
}
