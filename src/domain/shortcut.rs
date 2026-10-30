//! Target health is distinct from the shortcut file's own existence/identity.
use super::catalog::{Availability, Item, ItemKind};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShortcutStatus {
    Available(PathBuf),
    Missing(PathBuf),
    Inaccessible { target: PathBuf, reason: String },
    Unreadable(String),
    Unverified(String),
}
impl ShortcutStatus {
    pub fn target(&self) -> Option<&Path> {
        match self {
            Self::Available(p) | Self::Missing(p) | Self::Inaccessible { target: p, .. } => Some(p),
            _ => None,
        }
    }
    pub fn warning(&self) -> bool {
        !matches!(self, Self::Available(_) | Self::Unverified(_))
    }
    pub fn description(&self) -> String {
        match self {
            Self::Available(p) => format!("快捷方式目标：{}", p.display()),
            Self::Missing(p) => format!(
                "快捷方式目标不存在：{}\n快捷方式文件仍在；清理仅移除展示",
                p.display()
            ),
            Self::Inaccessible { target, reason } => {
                format!("快捷方式目标无法访问：{}\n{reason}", target.display())
            }
            Self::Unreadable(reason) => format!("快捷方式无法读取：{reason}"),
            Self::Unverified(reason) => format!("快捷方式目标未校验：{reason}"),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.target().is_some_and(|p| {
            !p.is_absolute() || p.as_os_str().len() > 32768 || p.to_string_lossy().contains('\0')
        }) {
            return Err("快捷方式目标路径无效".into());
        }
        let reason = match self {
            Self::Inaccessible { reason, .. }
            | Self::Unreadable(reason)
            | Self::Unverified(reason) => Some(reason),
            _ => None,
        };
        if reason.is_some_and(|r| r.len() > 32768 || r.contains('\0')) {
            return Err("快捷方式状态无效".into());
        }
        Ok(())
    }
}
impl Item {
    pub fn shortcut_status(&self) -> Option<&ShortcutStatus> {
        (self.kind == ItemKind::Shortcut
            && self.availability == Availability::Available
            && self
                .target
                .file_path()
                .and_then(Path::extension)
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        .then_some(self.metadata.shortcut.as_ref())
        .flatten()
    }
    pub fn target_missing(&self) -> bool {
        matches!(self.shortcut_status(), Some(ShortcutStatus::Missing(_)))
    }
    pub fn display_warning(&self) -> bool {
        self.availability != Availability::Available
            || self.shortcut_status().is_some_and(ShortcutStatus::warning)
    }
}
