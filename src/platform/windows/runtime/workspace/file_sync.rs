use super::*;
use crate::application::history::retarget_selection;
impl Manager {
    pub(super) fn retarget_files(&mut self, changes: &crate::domain::path_changes::PathChanges) {
        if changes.is_empty() {
            return;
        }
        if let Err(error) = self.history.retarget_files(changes) {
            self.history.clear();
            self.report(&format!(
                "已跟随文件身份更新映射；旧撤销记录无法安全迁移，已清空：{error}"
            ));
        }
        if let Some(selection) = &mut self.pending_selection {
            retarget_selection(selection, changes);
        }
        retarget_selection(&mut self.deferred_selection, changes);
        for cell in self.boxes.values() {
            let mut state = cell.borrow_mut();
            // Preserve indices/anchor until the new sorted projection reconciles.
            for item in &mut state.app.items {
                changes.item(item);
            }
            state.app.focused = state
                .app
                .focused
                .as_ref()
                .map(|target| changes.target(target));
        }
    }
}
