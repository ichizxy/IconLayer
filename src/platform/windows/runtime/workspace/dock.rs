use super::*;
use crate::{
    domain::dock::DockOptions,
    ui::dock::{DockDraft, DockItem},
};
pub(super) fn snapshot(manager: &Manager, id: GroupId) -> Option<DockDraft> {
    let config = manager.model.config();
    let group = config.groups.iter().find(|g| g.id == id)?;
    let display = config.presentation.get(&id).cloned().unwrap_or_default();
    if display.desktop.is_some() {
        return None;
    }
    Some(DockDraft {
        options: display.dock.map(|d| d.options),
        locked: display.locked,
        opacity: group.layout.opacity,
        pass_blank: group.layout.pass_blank,
    })
}
pub(super) fn items(manager: &Manager) -> Vec<DockItem> {
    manager
        .model
        .config()
        .groups
        .iter()
        .filter_map(|g| {
            snapshot(manager, g.id).map(|draft| DockItem {
                id: g.id,
                name: g.name.clone(),
                draft,
            })
        })
        .collect()
}
pub(super) fn apply(model: &mut Workspace, id: GroupId, draft: &DockDraft) -> Result<(), String> {
    if draft.options.is_none()
        && model
            .config()
            .presentation
            .get(&id)
            .is_none_or(|p| p.dock.is_none())
    {
        return Ok(());
    }
    let monitors = desktop::monitors();
    model.configure_dock(id, draft.options.clone(), &monitors)?;
    if draft.options.is_some() {
        let mut layout = model
            .config()
            .groups
            .iter()
            .find(|g| g.id == id)
            .ok_or("盒子不存在")?
            .layout
            .clone();
        layout.opacity = draft.opacity;
        layout.pass_blank = draft.pass_blank;
        model.update_layout(id, layout, &monitors)?;
        if model
            .config()
            .presentation
            .get(&id)
            .is_some_and(|p| p.locked)
            != draft.locked
        {
            model.edit_display(id, crate::application::workspace::DisplayEdit::Lock)?;
        }
    }
    Ok(())
}
pub(super) fn new(manager: &mut Manager, name: String) -> Result<(), String> {
    let id = manager
        .model
        .create_group(name, GroupKind::Classification, BoxLayout::default())?;
    manager
        .model
        .configure_dock(id, Some(DockOptions::default()), &desktop::monitors())?;
    manager.model.edit_display(
        id,
        crate::application::workspace::DisplayEdit::Sort(
            crate::domain::presentation::SortKey::Manual,
        ),
    )
}
