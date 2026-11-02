use super::*;
impl Manager {
    pub(super) fn restack(&self) -> AppResult<bool> {
        let boxes = self
            .model
            .config()
            .surface_stack()
            .into_iter()
            .filter_map(|id| self.boxes.get(&id).cloned())
            .collect();
        super::super::layering::arrange(boxes)
    }
}
