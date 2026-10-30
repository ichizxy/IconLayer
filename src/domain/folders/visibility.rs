use super::*;
impl Config {
    pub fn folder_hidden(&self, id: GroupId) -> bool {
        self.folders
            .iter()
            .any(|node| node.group == id && node.hidden)
    }
    pub fn visible_folder_children(&self, parent: GroupId) -> impl Iterator<Item = GroupId> + '_ {
        let show_hidden = self
            .presentation
            .get(&parent)
            .is_some_and(|p| p.show_hidden);
        self.folders
            .iter()
            .filter(move |node| node.parent == parent && (!node.hidden || show_hidden))
            .map(|node| node.group)
    }
    /// Every ancestor must be reachable through its parent's current display.
    /// This describes visibility only; opening a browser remains session state.
    pub fn folder_path_visible(&self, id: GroupId) -> bool {
        self.groups.iter().any(|g| g.id == id)
            && self.folder_path(id).into_iter().all(|id| {
                self.folders
                    .iter()
                    .find(|node| node.group == id)
                    .is_none_or(|node| {
                        !node.hidden
                            || self
                                .presentation
                                .get(&node.parent)
                                .is_some_and(|p| p.show_hidden)
                    })
            })
    }
    pub fn unhide_folder_children(&mut self, parent: GroupId) {
        for node in &mut self.folders {
            if node.parent == parent {
                node.hidden = false;
            }
        }
    }
}
