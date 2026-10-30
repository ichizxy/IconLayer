use super::*;
use crate::ui::appearance::{AppearanceDraft, AppearanceItem};
pub(super) fn snapshot(manager: &Manager) -> AppearanceDraft {
    AppearanceDraft {
        global: manager.model.config().preferences.appearance.clone(),
        boxes: manager
            .model
            .config()
            .box_stack()
            .into_iter()
            .filter_map(|id| {
                manager
                    .model
                    .config()
                    .groups
                    .iter()
                    .find(|g| g.id == id)
                    .map(|g| AppearanceItem {
                        id,
                        name: g.name.clone(),
                        value: manager
                            .model
                            .config()
                            .presentation
                            .get(&id)
                            .and_then(|p| p.appearance.clone()),
                    })
            })
            .collect(),
        selected: None,
    }
}
pub(super) fn apply(model: &mut Workspace, draft: &AppearanceDraft) -> Result<(), String> {
    let mut values = BTreeMap::new();
    for item in &draft.boxes {
        if values.insert(item.id, item.value.clone()).is_some() {
            return Err("外观设置包含重复盒子".into());
        }
    }
    model.apply_appearances(draft.global.clone(), values)
}
