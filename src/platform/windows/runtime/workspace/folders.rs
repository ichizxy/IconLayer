use super::*;
mod drag;
impl Manager {
    pub(super) fn folder_window(&self, id: GroupId) -> bool {
        self.model.config().folder_path_visible(id)
            && self.model.config().folder_path(id).into_iter().all(|id| {
                self.model.config().folder_parent(id).is_none() || self.folder_open.contains(&id)
            })
    }
    pub(super) fn open_folder(&mut self, id: GroupId) -> Result<(), String> {
        if self.model.config().folder_parent(id).is_none() {
            return Err("文件夹已不存在或移出层级".into());
        }
        if !self.model.config().folder_path_visible(id) {
            return Err("文件夹已隐藏，请先在上级显示已隐藏图标".into());
        }
        self.mark_folder_open(id);
        self.sync_boxes(false).map_err(|e| e.to_string())?;
        if let Some(cell) = self.boxes.get(&id) {
            unsafe {
                let window = cell.borrow().front;
                SetFocus(window);
            }
        }
        Ok(())
    }
    pub(super) fn mark_folder_open(&mut self, id: GroupId) {
        for ancestor in self.model.config().folder_path(id) {
            if self.model.config().folder_parent(ancestor).is_some() {
                self.folder_open.insert(ancestor);
            }
        }
    }
    pub(super) fn close_folder(&mut self, id: GroupId) -> Result<(), String> {
        if self.model.config().folder_parent(id).is_none() {
            return Ok(());
        }
        self.capture_layouts()?;
        let closing: Vec<_> = self
            .folder_open
            .iter()
            .copied()
            .filter(|child| self.model.config().folder_path(*child).contains(&id))
            .collect();
        for child in closing {
            self.folder_open.remove(&child);
        }
        self.sync_boxes(false).map_err(|e| e.to_string())
    }
}
impl Port {
    pub fn folder_parents(&self, id: GroupId) -> Vec<(GroupId, String)> {
        let Some(cell) = self.manager.upgrade() else {
            return Vec::new();
        };
        let Ok(manager) = cell.try_borrow() else {
            return Vec::new();
        };
        self.targets()
            .into_iter()
            .filter(|(parent, _)| !manager.model.config().folder_path(*parent).contains(&id))
            .collect()
    }
    pub fn folder_step(&self, id: GroupId, forward: bool) {
        let Some(cell) = self.manager.upgrade() else {
            return;
        };
        let action = {
            let Ok(manager) = cell.try_borrow() else {
                return;
            };
            let Some(parent) = manager.model.config().folder_parent(id) else {
                return;
            };
            let siblings: Vec<_> = manager
                .model
                .config()
                .visible_folder_children(parent)
                .collect();
            let Some(index) = siblings.iter().position(|child| *child == id) else {
                return;
            };
            if forward && index + 1 >= siblings.len() || !forward && index == 0 {
                return;
            }
            let before = if forward {
                siblings.get(index + 2).copied()
            } else {
                Some(siblings[index - 1])
            };
            Action::ReparentFolder(id, Some(parent), before)
        };
        self.send(action);
    }
}
