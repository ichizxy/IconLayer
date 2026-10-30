use super::*;
impl BoxSession {
    pub fn entry_count(&self) -> usize {
        self.items.len() + self.folders.len()
    }
    pub fn folder_at(&self, index: usize) -> Option<&crate::domain::folders::FolderLink> {
        self.folders.get(index.checked_sub(self.items.len())?)
    }
    pub fn folder_index(&self, id: u64) -> Option<usize> {
        self.folders
            .iter()
            .position(|f| f.id == id)
            .map(|i| self.items.len() + i)
    }
}
