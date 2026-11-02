use crate::domain::{
    catalog::{Availability, DirectorySnapshot, DirectoryState, Item, ItemKind, ItemTarget},
    layout::{BoxLayout, Monitor},
    organizer::{Config, Group, GroupId, GroupKind, Rule},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
mod appearance;
mod desktop;
mod desktop_import;
mod dock;
mod file_sync;
mod folders;
pub use file_sync::{RefreshChanges, SnapshotIdentityTracker};
mod layers;
mod maintenance;
mod native_references;
pub use native_references::NativeReferenceChanges;
mod presentation;
pub use presentation::DisplayEdit;

#[derive(Clone, Debug)]
pub struct GroupProjection {
    pub folders: Vec<crate::domain::folders::FolderLink>,
    pub folder_parent: Option<GroupId>,
    pub appearance: crate::domain::appearance::Appearance,
    pub group: Group,
    pub items: Vec<Item>,
    pub source_issues: Vec<(PathBuf, DirectoryState)>,
    pub presentation: crate::domain::presentation::BoxPresentation,
    pub filenames: crate::domain::presentation::FilenameVisibility,
    pub hidden_count: usize,
}
impl GroupProjection {
    pub fn entry_count(&self) -> usize {
        self.items.len() + self.folders.len()
    }
}

/// Owns workspace rules and projects immutable filesystem snapshots into boxes.
/// It has no filesystem mutation capability. Desktop items always remain visible
/// in exactly one classification box; mapped directories keep their own contents.
#[derive(Clone)]
pub struct Workspace {
    config: Config,
    desktop_roots: BTreeSet<PathBuf>,
    snapshots: BTreeMap<PathBuf, DirectorySnapshot>,
    shell_items: Vec<Item>,
    shell_snapshot_ready: bool,
}
impl Workspace {
    pub fn new(config: Config, desktop_roots: Vec<PathBuf>) -> Result<Self, String> {
        config.validate()?;
        if desktop_roots.iter().any(|root| !root.is_absolute()) {
            return Err("桌面根目录必须是绝对路径".into());
        }
        Ok(Self {
            config,
            desktop_roots: desktop_roots.into_iter().collect(),
            snapshots: BTreeMap::new(),
            shell_items: Vec::new(),
            shell_snapshot_ready: false,
        })
    }
    pub fn config(&self) -> &Config {
        &self.config
    }
    pub fn restore_organization(&mut self, mut config: Config) -> Result<(), String> {
        config.preferences.hotkey_enabled = self.config.preferences.hotkey_enabled;
        config
            .preferences
            .shortcuts
            .clone_from(&self.config.preferences.shortcuts);
        config.preferences.animation_fps = self.config.preferences.animation_fps;
        config.preferences.double_click_desktop = self.config.preferences.double_click_desktop;
        config.validate()?;
        self.config = config;
        Ok(())
    }
    /// A restored directory box must wait for its first fresh scan before its
    /// saved selection can be matched to real contents.
    pub fn directory_snapshot_pending(&self, id: GroupId) -> bool {
        self.config.groups.iter().any(|group| {
            group.id == id
                && matches!(&group.kind, GroupKind::Directory { root } if !self.snapshots.contains_key(root))
        })
    }
    pub fn scan_roots(&self) -> BTreeSet<PathBuf> {
        self.desktop_roots
            .iter()
            .cloned()
            .chain(self.config.groups.iter().filter_map(|g| match &g.kind {
                GroupKind::Directory { root } => Some(root.clone()),
                _ => None,
            }))
            .chain(
                self.config
                    .references
                    .iter()
                    .filter_map(|path| path.parent().map(PathBuf::from)),
            )
            .collect()
    }
    pub fn refresh(&mut self, snapshots: Vec<DirectorySnapshot>) -> RefreshChanges {
        let before = file_sync::observed(&self.snapshots);
        let roots = self.scan_roots();
        self.snapshots.retain(|root, _| roots.contains(root));
        for mut snapshot in snapshots {
            if roots.contains(&snapshot.root) {
                snapshot
                    .items
                    .retain(|item| item.target.file_path().is_some());
                self.snapshots.insert(snapshot.root.clone(), snapshot);
            }
        }
        let paths = file_sync::detect(&before, &self.snapshots);
        if paths.is_empty() {
            return RefreshChanges::default();
        }
        match paths.config(&mut self.config) {
            Ok(config_changed) => {
                let roots = self.scan_roots();
                self.snapshots.retain(|root, _| roots.contains(root));
                RefreshChanges {
                    paths,
                    config_changed,
                    warning: None,
                }
            }
            Err(warning) => RefreshChanges {
                warning: Some(warning),
                ..Default::default()
            },
        }
    }
    pub fn refresh_shell(&mut self, items: Vec<Item>) {
        self.shell_snapshot_ready = true;
        self.shell_items = items
            .into_iter()
            .filter(|item| matches!(item.target, ItemTarget::Shell(_)))
            .collect();
    }
    fn source_issues(
        &self,
        roots: impl Iterator<Item = PathBuf>,
    ) -> Vec<(PathBuf, DirectoryState)> {
        roots
            .filter_map(|root| {
                let state = self.snapshots.get(&root).map_or_else(
                    || DirectoryState::Inaccessible("正在读取目录".into()),
                    |snapshot| snapshot.state.clone(),
                );
                (state != DirectoryState::Ready).then_some((root, state))
            })
            .collect()
    }
    fn classified_items(&self) -> BTreeMap<GroupId, Vec<Item>> {
        let mut items = BTreeMap::new();
        for root in &self.desktop_roots {
            if let Some(snapshot) = self.snapshots.get(root) {
                for item in &snapshot.items {
                    items.insert(item.target.clone(), item.clone());
                }
            }
        }
        for path in &self.config.references {
            let target = ItemTarget::FileSystem(path.clone());
            if items.contains_key(&target) {
                continue;
            }
            let snapshot = path.parent().and_then(|parent| self.snapshots.get(parent));
            let item = snapshot
                .and_then(|snapshot| snapshot.items.iter().find(|item| item.target == target))
                .cloned()
                .unwrap_or_else(|| {
                    let availability = match snapshot.map(|s| &s.state) {
                        Some(DirectoryState::Ready | DirectoryState::Missing) => {
                            Availability::Missing
                        }
                        Some(
                            DirectoryState::Inaccessible(error) | DirectoryState::Partial(error),
                        ) => Availability::Inaccessible(error.clone()),
                        None => Availability::Inaccessible("正在校验映射".into()),
                    };
                    Item {
                        target: target.clone(),
                        name: self
                            .config
                            .remembered
                            .iter()
                            .find(|item| item.target == target)
                            .map(|item| item.name.clone())
                            .unwrap_or_else(|| {
                                path.file_name()
                                    .unwrap_or(path.as_os_str())
                                    .to_string_lossy()
                                    .into_owned()
                            }),
                        kind: self
                            .config
                            .remembered
                            .iter()
                            .find(|item| item.target == target)
                            .map(|item| item.kind)
                            .unwrap_or_else(|| {
                                if path.extension().is_some_and(|e| {
                                    e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url")
                                }) {
                                    ItemKind::Shortcut
                                } else {
                                    ItemKind::File
                                }
                            }),
                        availability,
                        metadata: Default::default(),
                    }
                });
            items.insert(target, item);
        }
        for item in &self.shell_items {
            items.insert(item.target.clone(), item.clone());
        }
        for item in &self.config.remembered {
            if matches!(item.target, ItemTarget::Shell(_)) && !items.contains_key(&item.target) {
                let mut missing = item.clone();
                missing.availability = if self.shell_snapshot_ready {
                    Availability::Missing
                } else {
                    Availability::Inaccessible("正在校验系统项目".into())
                };
                missing.metadata = Default::default();
                items.insert(missing.target.clone(), missing);
            }
        }
        let mut classified: BTreeMap<GroupId, Vec<Item>> = BTreeMap::new();
        for item in items.into_values() {
            classified
                .entry(self.config.classify(&item))
                .or_default()
                .push(item);
        }
        for items in classified.values_mut() {
            items.sort_by_cached_key(|item| (item.name.to_lowercase(), item.target.clone()));
        }
        classified
    }
    pub fn project(&self) -> Vec<GroupProjection> {
        let mut classified = self.classified_items();
        let counts = classified
            .iter()
            .map(|(id, items)| (*id, items.len()))
            .collect();
        let desktop_issues = self.source_issues(self.desktop_roots.iter().cloned());
        self.config
            .groups
            .iter()
            .map(|group| {
                let (mut items, source_issues) = match &group.kind {
                    GroupKind::Classification => (
                        classified.remove(&group.id).unwrap_or_default(),
                        desktop_issues.clone(),
                    ),
                    GroupKind::Directory { root } => (
                        self.snapshots
                            .get(root)
                            .map(|snapshot| snapshot.items.clone())
                            .unwrap_or_default(),
                        self.source_issues(std::iter::once(root.clone())),
                    ),
                };
                let presentation = self
                    .config
                    .presentation
                    .get(&group.id)
                    .cloned()
                    .unwrap_or_default();
                presentation.sort_items(&mut items);
                let hidden_count = items
                    .iter()
                    .filter(|item| presentation.hidden.contains(&item.target))
                    .count()
                    + self
                        .config
                        .folders
                        .iter()
                        .filter(|node| node.parent == group.id && node.hidden)
                        .count();
                if !presentation.show_hidden {
                    items.retain(|item| !presentation.hidden.contains(&item.target));
                }
                GroupProjection {
                    folders: self.folder_links_with_counts(group.id, &counts),
                    folder_parent: self.config.folder_parent(group.id),
                    appearance: self.config.effective_appearance(group.id),
                    group: group.clone(),
                    items,
                    source_issues,
                    presentation,
                    filenames: self.config.preferences.filenames.clone(),
                    hidden_count,
                }
            })
            .collect()
    }
    fn edit(
        &mut self,
        change: impl FnOnce(&mut Config) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut next = self.config.clone();
        change(&mut next)?;
        next.validate()?;
        self.config = next;
        Ok(())
    }
    pub fn create_group(
        &mut self,
        name: String,
        kind: GroupKind,
        layout: BoxLayout,
    ) -> Result<GroupId, String> {
        let id = (1..)
            .find(|id| self.config.groups.iter().all(|g| g.id != *id))
            .ok_or("没有可用盒子 ID")?;
        self.edit(|config| {
            config.groups.push(Group {
                id,
                name: name.trim().to_owned(),
                kind,
                layout,
            });
            Ok(())
        })?;
        Ok(id)
    }
    pub fn rename_group(&mut self, id: GroupId, name: String) -> Result<(), String> {
        self.edit(|config| {
            config
                .groups
                .iter_mut()
                .find(|g| g.id == id)
                .ok_or("盒子不存在")?
                .name = name.trim().to_owned();
            Ok(())
        })
    }
    pub fn remove_group(&mut self, id: GroupId) -> Result<(), String> {
        self.edit(|config| {
            if !config.groups.iter().any(|g| g.id == id) {
                return Err("盒子不存在".into());
            }
            config.remove_group(id);
            Ok(())
        })
    }
    pub fn assign(&mut self, paths: &[PathBuf], target: GroupId) -> Result<(), String> {
        self.edit(|config| {
            if !config.is_classification(target) {
                return Err("请选择有效的分类盒子，目录盒子不能接收引用".into());
            }
            for path in paths {
                config.assign(path.clone(), target)?;
            }
            Ok(())
        })
    }
    pub fn remove_mapping(&mut self, group: GroupId, path: &Path) -> Result<(), String> {
        self.remove_target(group, &ItemTarget::FileSystem(path.to_owned()))
    }
    pub fn assign_targets(&mut self, targets: &[ItemTarget], group: GroupId) -> Result<(), String> {
        self.edit(|config| {
            for target in targets {
                config.assign_target(target.clone(), group)?;
            }
            Ok(())
        })
    }
    /// A drop must never report success for a virtual item we cannot display.
    /// External file references are scanned; virtual items come from desktop Shell.
    pub fn map_drop(&mut self, targets: &[ItemTarget], group: GroupId) -> Result<(), String> {
        if targets.is_empty() {
            return Err("拖放项目为空".into());
        }
        if targets.iter().any(|target| {
            matches!(target, ItemTarget::Shell(_))
                && !self.shell_items.iter().any(|item| &item.target == target)
        }) {
            return Err(
                "系统项目尚未出现在当前桌面快照中，请刷新后重试；整组选中项目未改变归属".into(),
            );
        }
        self.assign_targets(targets, group)
    }
    pub fn remove_target(&mut self, group: GroupId, target: &ItemTarget) -> Result<(), String> {
        self.edit(|config| {
            if !config.is_classification(group) {
                return Err("目录盒子内容由真实目录决定，不能移除其中的单项映射".into());
            }
            config.remove_target(target);
            Ok(())
        })
    }
    pub fn replace_rules(&mut self, rules: Vec<Rule>) -> Result<(), String> {
        self.edit(|config| {
            config.rules = rules;
            Ok(())
        })
    }
    pub fn set_hotkey_enabled(&mut self, enabled: bool) {
        self.config.preferences.hotkey_enabled = enabled;
    }
    pub fn set_double_click_desktop(&mut self, enabled: bool) {
        self.config.preferences.double_click_desktop = enabled;
    }
    pub fn set_shortcuts(
        &mut self,
        shortcuts: crate::domain::shortcuts::Shortcuts,
    ) -> Result<(), String> {
        shortcuts.validate()?;
        self.config.preferences.shortcuts = shortcuts;
        Ok(())
    }
    pub fn set_animation_fps(&mut self, rate: crate::domain::preferences::FrameRate) {
        self.config.preferences.animation_fps = rate;
    }
    pub fn update_layout(
        &mut self,
        id: GroupId,
        mut layout: BoxLayout,
        monitors: &[Monitor],
    ) -> Result<(), String> {
        layout.recover(monitors);
        if self
            .config
            .presentation
            .get(&id)
            .is_some_and(|p| p.desktop.is_some())
        {
            if let Some(monitor) = monitors.iter().find(|m| m.name == layout.monitor) {
                layout.rect = monitor.work;
            }
            layout.collapsed = false;
            layout.opacity = 0;
            layout.pass_blank = true;
        }
        self.edit(|config| {
            config
                .groups
                .iter_mut()
                .find(|g| g.id == id)
                .ok_or("盒子不存在")?
                .layout = layout;
            Ok(())
        })
    }
}
