use super::icon_cache::IconCache;
use crate::domain::layout::{BoxLayout, Rect};
use crate::domain::{
    catalog::{Availability, DirectorySnapshot, DirectoryState, Item, ItemKind, ItemTarget},
    organizer::Config,
};
use std::collections::BTreeSet;
mod dock_hover;
mod folders;
mod item_details;
pub use dock_hover::DockHover;

/// Presentation session shared by synthetic diagnostics and real read-only previews.
/// Only the explicit synthetic flag allows test items; it is never persisted as files.
pub struct BoxSession {
    /// M0 desktop grid uses this same session in a standalone window.
    pub desktop_preview: bool,
    /// Active titleless desktop surface, distinct from the M0 preview chrome.
    pub desktop_surface: bool,
    pub focused: Option<ItemTarget>,
    pub keyboard_active: bool,
    pub free_preview: Option<Vec<crate::domain::desktop_surface::DesktopPosition>>,
    pub folder_drop_marker: Option<Rect>,
    pub folders: Vec<crate::domain::folders::FolderLink>,
    pub folder_parent: Option<crate::domain::organizer::GroupId>,
    pub dock_hover: DockHover,
    pub background_image: Option<std::sync::Arc<super::images::RasterImage>>,
    pub appearance: crate::domain::appearance::Appearance,
    /// Temporary input receiver only while this application is dragging items.
    pub capture_desktop_drop: bool,
    /// Native desktop icons remain holes in a temporary drop receiver.
    pub desktop_drop_holes: Vec<Rect>,
    pub layout: BoxLayout,
    pub items: Vec<Item>,
    pub title: String,
    pub status: String,
    pub synthetic: bool,
    pub selected: Vec<usize>,
    pub selection_anchor: Option<usize>,
    pub scroll: usize,
    /// Fractional row offset, independent of monitor DPI.
    pub scroll_fraction: f64,
    pub icons: IconCache,
    pub selection_box: Option<Rect>,
    pub presentation: crate::domain::presentation::BoxPresentation,
    pub filenames: crate::domain::presentation::FilenameVisibility,
}

impl BoxSession {
    pub fn desktop_grid_active(&self) -> bool {
        self.presentation.desktop.is_some() && (self.desktop_preview || self.desktop_surface)
    }
}

impl Default for BoxSession {
    fn default() -> Self {
        Self {
            desktop_preview: false,
            desktop_surface: false,
            focused: None,
            keyboard_active: false,
            free_preview: None,
            folder_drop_marker: None,
            folders: Vec::new(),
            folder_parent: None,
            dock_hover: DockHover::default(),
            background_image: None,
            appearance: Default::default(),
            capture_desktop_drop: false,
            desktop_drop_holes: Vec::new(),
            layout: BoxLayout::default(),
            items: (1..=36)
                .map(|i| Item {
                    target: ItemTarget::FileSystem(Default::default()),
                    name: format!("测试项目 {i:02} — 不是文件映射.txt"),
                    kind: ItemKind::File,
                    availability: Availability::Available,
                    metadata: Default::default(),
                })
                .collect(),
            selected: Vec::new(),
            selection_anchor: None,
            scroll: 0,
            scroll_fraction: 0.0,
            title: "透明盒子 · 测试项目".into(),
            status: "原型 · 无真实文件操作".into(),
            synthetic: true,
            icons: IconCache::default(),
            selection_box: None,
            presentation: Default::default(),
            filenames: Default::default(),
        }
    }
}

impl BoxSession {
    pub fn scroll_position(&self) -> f64 {
        self.scroll as f64 + self.scroll_fraction
    }
    pub fn set_scroll_position(&mut self, position: f64) {
        let position = if position.is_finite() {
            position.max(0.0)
        } else {
            0.0
        };
        self.scroll = position.floor() as usize;
        self.scroll_fraction = position.fract();
    }
    pub fn apply_projection(&mut self, projection: super::workspace::GroupProjection) {
        self.desktop_surface = projection.presentation.desktop.is_some()
            && !self.desktop_preview
            && !self.capture_desktop_drop;
        self.free_preview = None;
        self.folder_drop_marker = None;
        self.folders = projection.folders;
        self.folder_parent = projection.folder_parent;
        self.dock_hover = DockHover::default();
        if self.appearance.background.as_ref().map(|b| &b.asset)
            != projection.appearance.background.as_ref().map(|b| &b.asset)
        {
            self.background_image = None;
        }
        self.appearance = projection.appearance;
        if !self.appearance.title_visible && projection.presentation.dock.is_none() {
            self.layout.collapsed = false;
        }
        let anchor = self
            .selection_anchor
            .and_then(|i| self.items.get(i))
            .map(|i| i.target.clone());
        let selected: BTreeSet<_> = self
            .selected
            .iter()
            .filter_map(|index| self.items.get(*index).map(|item| item.target.clone()))
            .collect();
        self.title = projection.group.name;
        self.items = projection.items;
        self.reconcile_focus();
        if self.presentation.view != projection.presentation.view
            || self.presentation.dock != projection.presentation.dock
        {
            self.set_scroll_position(0.0);
        }
        self.presentation = projection.presentation;
        self.filenames = projection.filenames;
        self.selection_anchor =
            anchor.and_then(|target| self.items.iter().position(|item| item.target == target));
        self.selected = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| selected.contains(&item.target))
            .map(|(index, _)| index)
            .collect();
        self.status = if projection.source_issues.is_empty() {
            format!(
                "{} 项 · {}",
                self.entry_count(),
                match projection.group.kind {
                    crate::domain::organizer::GroupKind::Classification =>
                        "文件位置保持不变".to_owned(),
                    crate::domain::organizer::GroupKind::Directory { root } =>
                        root.display().to_string(),
                }
            )
        } else {
            projection
                .source_issues
                .into_iter()
                .map(|(root, state)| {
                    let reason = match state {
                        DirectoryState::Ready => String::new(),
                        DirectoryState::Missing => "目录不存在".to_owned(),
                        DirectoryState::Inaccessible(error) => format!("不可访问：{error}"),
                        DirectoryState::Partial(error) => format!("部分读取失败：{error}"),
                    };
                    format!("{}：{reason}", root.display())
                })
                .collect::<Vec<_>>()
                .join("；")
        };
        if projection.hidden_count > 0 {
            self.status
                .push_str(&format!(" · 隐藏 {}", projection.hidden_count));
        }
        self.append_item_warnings();
    }
    pub fn preview(title: String) -> Self {
        Self {
            items: Vec::new(),
            title,
            status: "正在后台读取目录…".into(),
            synthetic: false,
            ..Self::default()
        }
    }

    pub fn apply_snapshots(
        &mut self,
        snapshots: Vec<DirectorySnapshot>,
        config: &Config,
        classify: bool,
    ) {
        self.free_preview = None;
        let anchor = self
            .selection_anchor
            .and_then(|i| self.items.get(i))
            .map(|i| i.target.clone());
        let selection: BTreeSet<_> = self
            .selected
            .iter()
            .filter_map(|index| self.items.get(*index).map(|i| i.target.clone()))
            .collect();
        self.items.clear();
        let mut seen = BTreeSet::new();
        let mut warnings = Vec::new();
        for snapshot in snapshots {
            match snapshot.state {
                DirectoryState::Ready => {}
                DirectoryState::Missing => warnings.push("目录不存在".to_string()),
                DirectoryState::Inaccessible(error) => {
                    warnings.push(format!("目录不可访问：{error}"))
                }
                DirectoryState::Partial(error) => {
                    warnings.push(format!("部分项目读取失败：{error}"))
                }
            }
            for mut item in snapshot.items {
                if !seen.insert(item.target.clone()) {
                    continue;
                }
                if classify {
                    let id = config.classify(&item);
                    if let Some(group) = config.groups.iter().find(|g| g.id == id) {
                        item.name = format!("[{}] {}", group.name, item.name);
                    }
                }
                self.items.push(item);
            }
        }
        self.reconcile_focus();
        self.selection_anchor =
            anchor.and_then(|target| self.items.iter().position(|item| item.target == target));
        self.selected = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| selection.contains(&item.target))
            .map(|(index, _)| index)
            .collect();
        self.status = if warnings.is_empty() {
            format!("{} 项 · 文件位置保持不变", self.items.len())
        } else {
            warnings.join("；")
        };
        self.append_item_warnings();
    }
    pub fn select(&mut self, index: usize, extend: bool) {
        self.focused = self.items.get(index).map(|item| item.target.clone());
        self.selection_anchor = (index < self.items.len()).then_some(index);
        if !extend {
            self.selected.clear();
        }
        if let Some(position) = self.selected.iter().position(|&i| i == index) {
            self.selected.remove(position);
        } else if index < self.items.len() {
            self.selected.push(index);
        }
    }
    fn reconcile_focus(&mut self) {
        if self
            .focused
            .as_ref()
            .is_some_and(|t| !self.items.iter().any(|i| &i.target == t))
        {
            self.focused = None;
        }
    }
    pub fn navigate_selection(&mut self, index: usize, control: bool, shift: bool, toggle: bool) {
        if index >= self.items.len() {
            return;
        }
        if shift {
            self.select_range(index, control);
        } else if toggle || !control {
            self.select(index, control && toggle);
        } else {
            self.focused = Some(self.items[index].target.clone());
        }
    }
    /// Shift changes the range endpoint without moving its original anchor.
    /// Ctrl+Shift adds the range to the selection already present in this box.
    pub fn select_range(&mut self, index: usize, extend: bool) {
        if index >= self.items.len() {
            return;
        }
        self.focused = Some(self.items[index].target.clone());
        let anchor = self
            .selection_anchor
            .filter(|i| *i < self.items.len())
            .unwrap_or(index);
        self.selection_anchor = Some(anchor);
        if !extend {
            self.selected.clear();
        }
        for current in anchor.min(index)..=anchor.max(index) {
            if !self.selected.contains(&current) {
                self.selected.push(current);
            }
        }
    }
}
