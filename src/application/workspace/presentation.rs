use super::*;
use crate::domain::presentation::{BoxPresentation, FilenameVisibility, SortKey, ViewMode};

#[derive(Clone, Debug)]
pub enum DisplayEdit {
    DesktopPositions {
        expected: crate::domain::desktop_surface::DesktopSurface,
        positions: Vec<crate::domain::desktop_surface::DesktopPosition>,
    },
    FreeLayout(bool),
    Place {
        expected: crate::domain::free_layout::FreeLayout,
        positions: Vec<crate::domain::desktop_surface::DesktopPosition>,
    },
    Sort(SortKey),
    Reverse,
    View(ViewMode),
    Lock,
    Snapping(crate::domain::layout_snap::SnapOptions),
    Hide(Vec<ItemTarget>),
    ShowHidden,
    UnhideAll,
    Reorder {
        targets: Vec<ItemTarget>,
        before: Option<ItemTarget>,
    },
}
impl Workspace {
    pub fn edit_display(&mut self, id: GroupId, change: DisplayEdit) -> Result<(), String> {
        let projection = self
            .project()
            .into_iter()
            .find(|p| p.group.id == id)
            .ok_or("盒子不存在")?;
        let visible: Vec<_> = projection.items.iter().map(|i| i.target.clone()).collect();
        self.edit(|config| {
            let display = config.presentation.entry(id).or_default();
            match change {
                DisplayEdit::DesktopPositions {
                    expected,
                    positions,
                } => {
                    if display.desktop.as_ref() != Some(&expected)
                        || positions.iter().any(|p| !visible.contains(&p.target))
                    {
                        return Err("散放项目或坐标已改变，请重试".into());
                    }
                    display.desktop =
                        Some(crate::domain::desktop_surface::DesktopSurface { positions });
                }
                DisplayEdit::Sort(key) => {
                    display.sort = key;
                    display.free.enabled = false;
                }
                DisplayEdit::FreeLayout(enabled) => {
                    if display.desktop.is_some() || display.dock.is_some() {
                        return Err("此视图不能启用盒内自由布局".into());
                    }
                    display.free.enabled = enabled;
                    if enabled && !display.view.grid() {
                        display.view = ViewMode::MediumIcons;
                    }
                }
                DisplayEdit::Place {
                    expected,
                    positions,
                } => {
                    if !display.free_active()
                        || display.locked
                        || display.free != expected
                        || positions.is_empty()
                        || positions.iter().any(|p| !visible.contains(&p.target))
                    {
                        return Err("自由布局项目或视图已改变，请重试".into());
                    }
                    display.free.place(positions)?;
                }
                DisplayEdit::Reverse => display.descending = !display.descending,
                DisplayEdit::View(mode) => display.view = mode,
                DisplayEdit::Lock => display.locked = !display.locked,
                DisplayEdit::Snapping(options) => display.snapping = options,
                DisplayEdit::Hide(targets) => {
                    if targets.iter().any(|t| !visible.contains(t)) {
                        return Err("隐藏项目已改变，请刷新后重试".into());
                    }
                    display.hidden.extend(targets);
                }
                DisplayEdit::ShowHidden => display.show_hidden = !display.show_hidden,
                DisplayEdit::UnhideAll => {
                    display.hidden.clear();
                    display.show_hidden = false;
                    config.unhide_folder_children(id);
                }
                DisplayEdit::Reorder { targets, before } => {
                    if targets.is_empty()
                        || targets.iter().any(|t| !visible.contains(t))
                        || before.as_ref().is_some_and(|t| !visible.contains(t))
                    {
                        return Err("排序项目已改变，请刷新后重试".into());
                    }
                    display.reorder(&visible, &targets, before.as_ref());
                }
            }
            Ok(())
        })
    }
    pub fn set_filenames(&mut self, filenames: FilenameVisibility) -> Result<(), String> {
        self.edit(|config| {
            config.preferences.filenames = filenames;
            Ok(())
        })
    }
    pub fn reset_display(&mut self, id: GroupId) -> Result<(), String> {
        self.edit(|config| {
            if !config.groups.iter().any(|g| g.id == id) {
                return Err("盒子不存在".into());
            }
            config.unhide_folder_children(id);
            let desktop = config.presentation.get(&id).and_then(|p| p.desktop.clone());
            if let Some(dock) = config.presentation.get(&id).and_then(|p| p.dock.as_ref()) {
                config
                    .groups
                    .iter_mut()
                    .find(|g| g.id == id)
                    .ok_or("盒子不存在")?
                    .layout = dock.box_layout.clone();
            }
            if !config.preferences.appearance.title_visible {
                config
                    .groups
                    .iter_mut()
                    .find(|g| g.id == id)
                    .ok_or("盒子不存在")?
                    .layout
                    .collapsed = false;
            }
            config.presentation.insert(
                id,
                BoxPresentation {
                    desktop: desktop.clone(),
                    view: if desktop.is_some() {
                        ViewMode::MediumIcons
                    } else {
                        ViewMode::List
                    },
                    locked: desktop.is_some(),
                    ..Default::default()
                },
            );
            Ok(())
        })
    }
    /// A classification drop can optionally insert at a visible item. Directory
    /// reordering is a separate display command and never becomes a file move.
    pub fn map_drop_before(
        &mut self,
        targets: &[ItemTarget],
        id: GroupId,
        before: Option<ItemTarget>,
    ) -> Result<(), String> {
        let mut next = self.clone();
        next.map_drop(targets, id)?;
        if let Some(display) = next.config.presentation.get_mut(&id) {
            for target in targets {
                display.hidden.remove(target);
            }
        }
        if before.is_some()
            || next
                .config
                .presentation
                .get(&id)
                .is_some_and(|d| d.sort == SortKey::Manual)
        {
            let projection = next
                .project()
                .into_iter()
                .find(|p| p.group.id == id)
                .ok_or("盒子不存在")?;
            let visible: Vec<_> = projection.items.iter().map(|i| i.target.clone()).collect();
            if before.as_ref().is_some_and(|t| !visible.contains(t)) {
                return Err("排序目标已改变，请重试".into());
            }
            let display = next.config.presentation.entry(id).or_default();
            // New references may still await scanning; store their position,
            // without manufacturing entries in mapped directories.
            display.reorder(&visible, targets, before.as_ref());
            next.config.validate()?;
        }
        self.config = next.config;
        Ok(())
    }
}
