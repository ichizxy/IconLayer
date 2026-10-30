use super::catalog::{Item, ItemKind, ItemTarget};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortKey {
    Manual,
    #[default]
    Name,
    Modified,
    Size,
}
impl SortKey {
    pub const ALL: [Self; 4] = [Self::Manual, Self::Name, Self::Modified, Self::Size];
    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "手动",
            Self::Name => "名称",
            Self::Modified => "修改时间",
            Self::Size => "大小",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    Details,
    #[default]
    List,
    SmallIcons,
    MediumIcons,
    LargeIcons,
    ExtraLargeIcons,
}
impl ViewMode {
    pub const ALL: [Self; 6] = [
        Self::Details,
        Self::List,
        Self::SmallIcons,
        Self::MediumIcons,
        Self::LargeIcons,
        Self::ExtraLargeIcons,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Details => "详细列表",
            Self::List => "列表",
            Self::SmallIcons => "小图标",
            Self::MediumIcons => "中图标",
            Self::LargeIcons => "大图标",
            Self::ExtraLargeIcons => "超大图标",
        }
    }
    pub fn step(self, larger: bool) -> Self {
        let index = Self::ALL.iter().position(|mode| *mode == self).unwrap_or(1);
        Self::ALL[if larger {
            (index + 1).min(5)
        } else {
            index.saturating_sub(1)
        }]
    }
    pub fn icon_size(self) -> i32 {
        match self {
            Self::Details => 24,
            Self::List | Self::SmallIcons => 32,
            Self::MediumIcons => 48,
            Self::LargeIcons => 64,
            Self::ExtraLargeIcons => 96,
        }
    }
    pub fn grid(self) -> bool {
        !matches!(self, Self::List | Self::Details)
    }
}

/// Stored independently of geometry so a delayed layout event cannot overwrite
/// sorting, hidden targets or a manual order just committed by another command.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxPresentation {
    pub free: super::free_layout::FreeLayout,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appearance: Option<super::appearance::Appearance>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dock: Option<super::dock::DockPresentation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop: Option<super::desktop_surface::DesktopSurface>,
    pub sort: SortKey,
    pub descending: bool,
    pub order: Vec<ItemTarget>,
    pub hidden: BTreeSet<ItemTarget>,
    pub show_hidden: bool,
    pub view: ViewMode,
    pub locked: bool,
    pub snapping: super::layout_snap::SnapOptions,
}
impl BoxPresentation {
    pub fn free_active(&self) -> bool {
        self.free.enabled && self.view.grid() && self.dock.is_none() && self.desktop.is_none()
    }
    pub fn validate(&self) -> Result<(), String> {
        self.free.validate()?;
        if let Some(style) = &self.appearance {
            style.validate()?;
        }
        if let Some(dock) = &self.dock {
            dock.validate()?;
            if self.desktop.is_some() {
                return Err("原生桌面归属不能同时是 Dock".into());
            }
        }
        if let Some(desktop) = &self.desktop {
            let targets: BTreeSet<_> = desktop.positions.iter().map(|p| &p.target).collect();
            if desktop.positions.len() > 32768
                || targets.len() != desktop.positions.len()
                || desktop
                    .positions
                    .iter()
                    .any(|p| p.x.abs_diff(0) > 65536 || p.y.abs_diff(0) > 65536)
            {
                return Err("桌面散放位置无效".into());
            }
            for target in targets {
                match target {
                    ItemTarget::FileSystem(p) if !p.is_absolute() => {
                        return Err("桌面项目需要绝对路径".into());
                    }
                    ItemTarget::Shell(id)
                        if id.is_empty() || id.contains('\0') || id.len() > 32768 =>
                    {
                        return Err("桌面系统项目标识无效".into());
                    }
                    _ => {}
                }
            }
        }
        if self.order.len() > 32768 || self.hidden.len() > 32768 {
            return Err("排序或隐藏项目超过 32768 项限制".into());
        }
        let unique: BTreeSet<_> = self.order.iter().collect();
        if unique.len() != self.order.len() {
            return Err("手动顺序包含重复项目".into());
        }
        for target in self.order.iter().chain(&self.hidden) {
            match target {
                ItemTarget::FileSystem(path) if !path.is_absolute() => {
                    return Err("显示设置需要绝对文件路径".into());
                }
                ItemTarget::Shell(id) if id.is_empty() || id.len() > 32768 || id.contains('\0') => {
                    return Err("显示设置的系统标识无效".into());
                }
                _ => {}
            }
        }
        Ok(())
    }
    /// Unknown metadata stays at the end in either direction. Equal keys use a
    /// stable name/identity tie-breaker, independent of scan enumeration order.
    pub fn sort_items(&self, items: &mut [Item]) {
        let ranks: BTreeMap<_, _> = self.order.iter().enumerate().map(|(i, t)| (t, i)).collect();
        items.sort_by_cached_key(|item| (item.name.to_lowercase(), item.target.clone()));
        if self.sort == SortKey::Name {
            if self.descending {
                items.reverse();
            }
            return;
        }
        items.sort_by(|a, b| {
            let compare_known = |a: Option<u64>, b: Option<u64>| match (a, b) {
                (Some(a), Some(b)) => {
                    if self.descending {
                        b.cmp(&a)
                    } else {
                        a.cmp(&b)
                    }
                }
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                _ => Ordering::Equal,
            };
            match self.sort {
                SortKey::Name => Ordering::Equal,
                SortKey::Modified => compare_known(a.metadata.modified_ms, b.metadata.modified_ms),
                SortKey::Size => compare_known(a.metadata.size_bytes, b.metadata.size_bytes),
                SortKey::Manual => compare_known(
                    ranks.get(&a.target).map(|v| *v as u64),
                    ranks.get(&b.target).map(|v| *v as u64),
                ),
            }
        });
    }
    /// Snapshot the currently visible order and insert the dragged block before
    /// the target. Hidden/stale entries remain recoverable after the visible set.
    pub fn reorder(
        &mut self,
        visible: &[ItemTarget],
        dragged: &[ItemTarget],
        before: Option<&ItemTarget>,
    ) {
        let moving: BTreeSet<_> = dragged.iter().collect();
        if before.is_some_and(|target| moving.contains(target)) {
            return;
        }
        let mut result: Vec<_> = visible
            .iter()
            .filter(|target| !moving.contains(target))
            .cloned()
            .collect();
        let index = before
            .and_then(|target| result.iter().position(|t| t == target))
            .unwrap_or(result.len());
        let mut unique = BTreeSet::new();
        let block = dragged
            .iter()
            .filter(|target| unique.insert((*target).clone()))
            .cloned();
        result.splice(index..index, block);
        let mut seen: BTreeSet<_> = result.iter().cloned().collect();
        result.extend(
            self.order
                .iter()
                .filter(|t| seen.insert((*t).clone()))
                .cloned(),
        );
        self.order = result;
        self.sort = SortKey::Manual;
        self.descending = false;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilenameVisibility {
    pub hide_shortcut_extension: bool,
    /// Extension -> whether to display it. Explicit overrides win over the
    /// shortcut default. Labels change; paths and launch targets never do.
    pub extensions: BTreeMap<String, bool>,
}
impl FilenameVisibility {
    pub fn display_name(&self, item: &Item) -> String {
        if matches!(item.kind, ItemKind::Folder | ItemKind::Shell) {
            return item.name.clone();
        }
        let Some(extension) = item
            .target
            .file_path()
            .and_then(|p| p.extension())
            .and_then(|s| s.to_str())
        else {
            return item.name.clone();
        };
        let show = self
            .extensions
            .get(&extension.to_lowercase())
            .copied()
            .unwrap_or(!(self.hide_shortcut_extension && item.kind == ItemKind::Shortcut));
        if !show {
            if let Some((stem, suffix)) = item.name.rsplit_once('.') {
                if !stem.is_empty() && suffix.eq_ignore_ascii_case(extension) {
                    return stem.into();
                }
            }
        }
        item.name.clone()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.extensions.len() > 1024
            || self.extensions.keys().any(|key| {
                key.is_empty()
                    || key.len() > 128
                    || key != &key.to_lowercase()
                    || key
                        .chars()
                        .any(|c| c.is_whitespace() || ".*/\\:\0".contains(c))
            })
        {
            return Err("后缀显示设置无效".into());
        }
        Ok(())
    }
}
