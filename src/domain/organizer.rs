mod validation;
use super::{
    catalog::{Item, ItemKind, ItemTarget},
    layout::BoxLayout,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub type GroupId = u64;
pub const CURRENT_SCHEMA: u32 = 2;
fn valid_shell_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32768 && !id.contains('\0')
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum GroupKind {
    Classification,
    Directory { root: PathBuf },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub id: GroupId,
    pub name: String,
    pub kind: GroupKind,
    pub layout: BoxLayout,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Matcher {
    Extensions(Vec<String>),
    NameContains(String),
    Kind(ItemKind),
}

impl Matcher {
    fn matches(&self, item: &Item) -> bool {
        match self {
            Self::Extensions(values) => {
                item.kind != ItemKind::Folder
                    && item
                        .target
                        .file_path()
                        .and_then(Path::extension)
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| {
                            values.iter().any(|value| {
                                extension.eq_ignore_ascii_case(value.trim_start_matches('.'))
                            })
                        })
            }
            Self::NameContains(value) => {
                !value.is_empty() && item.name.to_lowercase().contains(&value.to_lowercase())
            }
            Self::Kind(kind) => *kind == item.kind,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub priority: i32,
    pub target: GroupId,
    pub matcher: Matcher,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub double_click_desktop: bool,
    pub appearance: super::appearance::Appearance,
    pub hotkey_enabled: bool,
    pub shortcuts: super::shortcuts::Shortcuts,
    pub animation_fps: super::preferences::FrameRate,
    pub filenames: super::presentation::FilenameVisibility,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            double_click_desktop: true,
            appearance: Default::default(),
            hotkey_enabled: true,
            shortcuts: Default::default(),
            animation_fps: super::preferences::FrameRate::default(),
            filenames: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<super::folders::FolderNode>,
    pub schema: u32,
    pub groups: Vec<Group>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_order: Vec<GroupId>,
    pub fallback: GroupId,
    pub rules: Vec<Rule>,
    pub manual: BTreeMap<PathBuf, GroupId>,
    pub references: BTreeSet<PathBuf>,
    #[serde(default)]
    pub shell_manual: BTreeMap<String, GroupId>,
    #[serde(default)]
    pub preferences: Preferences,
    #[serde(default)]
    pub presentation: BTreeMap<GroupId, super::presentation::BoxPresentation>,
    /// Last known identities saved by an explicit local backup. They are hints
    /// for missing references, never entries injected into a mapped directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remembered: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_recovery_group: Option<GroupId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_recoveries: Vec<super::native_reference::NativeReferenceRecovery>,
}

impl Default for Config {
    fn default() -> Self {
        let mut config = Self {
            folders: Vec::new(),
            schema: CURRENT_SCHEMA,
            groups: Vec::new(),
            layer_order: Vec::new(),
            fallback: 1,
            rules: Vec::new(),
            manual: BTreeMap::new(),
            references: BTreeSet::new(),
            shell_manual: BTreeMap::new(),
            preferences: Preferences::default(),
            presentation: BTreeMap::new(),
            remembered: Vec::new(),
            native_recovery_group: None,
            native_recoveries: Vec::new(),
        };
        for (id, name) in [
            (1, "其他"),
            (2, "文档"),
            (3, "图片"),
            (4, "音视频"),
            (5, "压缩包"),
            (6, "程序"),
            (7, "快捷方式"),
            (8, "文件夹"),
        ] {
            let mut layout = BoxLayout::default();
            layout.rect.x += ((id - 1) % 4) as i32 * 440;
            layout.rect.y += ((id - 1) / 4) as i32 * 460;
            config.groups.push(Group {
                id,
                name: name.into(),
                kind: GroupKind::Classification,
                layout,
            });
        }
        for (target, values) in [
            (2, "txt md pdf doc docx xls xlsx ppt pptx csv rtf"),
            (3, "png jpg jpeg gif bmp webp svg ico"),
            (4, "mp3 wav flac ogg mp4 mkv avi mov"),
            (5, "zip 7z rar tar gz bz2 xz"),
            (6, "exe msi bat cmd ps1"),
        ] {
            config.rules.push(Rule {
                priority: 0,
                target,
                matcher: Matcher::Extensions(values.split_whitespace().map(String::from).collect()),
            });
        }
        config.rules.push(Rule {
            priority: 100,
            target: 7,
            matcher: Matcher::Kind(ItemKind::Shortcut),
        });
        config.rules.push(Rule {
            priority: 100,
            target: 8,
            matcher: Matcher::Kind(ItemKind::Folder),
        });
        config
    }
}

impl Config {
    pub fn is_classification(&self, id: GroupId) -> bool {
        self.groups
            .iter()
            .any(|g| g.id == id && matches!(g.kind, GroupKind::Classification))
    }

    /// One classification group per desktop/reference item. Equal-priority rules
    /// keep their configured order. No filesystem access or mutation is possible here.
    pub fn classify(&self, item: &Item) -> GroupId {
        let manual = match &item.target {
            ItemTarget::FileSystem(path) => self.manual.get(path),
            ItemTarget::Shell(id) => self.shell_manual.get(id),
        };
        if let Some(id) = manual.filter(|id| self.is_classification(**id)) {
            return *id;
        }
        let mut result = self.fallback;
        let mut priority = None;
        for rule in &self.rules {
            if self.is_classification(rule.target)
                && rule.matcher.matches(item)
                && priority.is_none_or(|p| rule.priority > p)
            {
                priority = Some(rule.priority);
                result = rule.target;
            }
        }
        result
    }

    pub fn assign(&mut self, path: PathBuf, target: GroupId) -> Result<(), String> {
        if !self.is_classification(target) {
            return Err("目录盒子不能接收引用；请明确选择真实复制或移动".into());
        }
        if !path.is_absolute() {
            return Err("映射需要绝对路径".into());
        }
        self.references.insert(path.clone());
        self.native_recoveries
            .retain(|r| r.target.file_path() != Some(path.as_path()));
        self.manual.insert(path, target);
        Ok(())
    }

    pub fn remove_reference(&mut self, path: &Path) {
        self.remembered
            .retain(|item| item.target.file_path() != Some(path));
        self.references.remove(path);
        self.manual.remove(path);
        self.native_recoveries
            .retain(|r| r.target.file_path() != Some(path));
    }
    pub fn assign_target(&mut self, target: ItemTarget, group: GroupId) -> Result<(), String> {
        match target {
            ItemTarget::FileSystem(path) => self.assign(path, group),
            ItemTarget::Shell(id) => {
                if !valid_shell_id(&id) {
                    return Err("系统项目标识无效".into());
                }
                if !self.is_classification(group) {
                    return Err("系统项目只能归到分类盒子".into());
                }
                self.native_recoveries.retain(
                    |r| !matches!(&r.target, ItemTarget::Shell(existing) if existing == &id),
                );
                self.shell_manual.insert(id, group);
                Ok(())
            }
        }
    }
    pub fn remove_target(&mut self, target: &ItemTarget) {
        self.native_recoveries.retain(|r| &r.target != target);
        match target {
            ItemTarget::FileSystem(path) => self.remove_reference(path),
            ItemTarget::Shell(id) => {
                self.shell_manual.remove(id);
                self.remembered.retain(|item| &item.target != target);
            }
        }
    }

    pub fn remove_group(&mut self, id: GroupId) {
        self.unlink_folder(id);
        self.layer_order.retain(|group| *group != id);
        if self.native_recovery_group == Some(id) {
            self.native_recovery_group = None;
            self.native_recoveries.clear();
        } else {
            self.native_recoveries.retain(|r| r.previous_group != id);
        }
        self.presentation.remove(&id);
        self.groups.retain(|g| g.id != id);
        self.rules.retain(|r| r.target != id);
        self.manual.retain(|_, value| *value != id);
        self.shell_manual.retain(|_, value| *value != id);
        if !self.is_classification(self.fallback) {
            let new_id = (1..)
                .find(|id| self.groups.iter().all(|g| g.id != *id))
                .expect("at most 128 validated groups");
            self.fallback = new_id;
            self.groups.push(Group {
                id: new_id,
                name: "其他".into(),
                kind: GroupKind::Classification,
                layout: BoxLayout::default(),
            });
        }
    }
}
