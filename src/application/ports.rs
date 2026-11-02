use super::AppResult;
use crate::domain::{
    catalog::{DirectorySnapshot, Item, ItemTarget},
    organizer::Config,
};
use std::path::Path;

pub trait FileCatalog: Send + 'static {
    fn scan(&self, root: &Path) -> DirectorySnapshot;

    /// None means this request was cancelled, never an empty/partial directory.
    /// Backends may check between entries; an already pending OS call need not
    /// support interruption. The caller must also reject stale completed results.
    fn scan_cancellable(
        &self,
        root: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<DirectorySnapshot> {
        if cancelled() {
            return None;
        }
        let snapshot = self.scan(root);
        (!cancelled()).then_some(snapshot)
    }
}

pub struct LoadedConfig {
    pub config: Config,
    pub recovered_backup: bool,
}
pub trait ConfigRepository {
    fn load(&self) -> AppResult<Option<LoadedConfig>>;
    fn save(&self, config: &Config) -> AppResult<()>;
}

/// User-managed local snapshots, separate from the active config's rolling .bak.
pub trait BackupRepository: Send + 'static {
    fn create(&self, config: &Config) -> AppResult<std::path::PathBuf>;
    fn read(&self, path: &Path) -> AppResult<Config>;
}

/// Portable appearance only; no file mappings, paths, hotkeys or layout restore.
/// Export always creates a unique file in the user-selected existing folder.
pub trait ThemeRepository: Send + Sync + 'static {
    fn import(&self, path: &Path) -> AppResult<crate::domain::appearance::Appearance>;
    fn export(
        &self,
        directory: &Path,
        appearance: &crate::domain::appearance::Appearance,
    ) -> AppResult<std::path::PathBuf>;
}

/// Premultiplied BGRA pixels; independent of native handles or UI framework types.
#[derive(Clone, Debug)]
pub struct IconImage {
    pub size: u32,
    pub pixels: Vec<u32>,
}

/// Implementations are constructed and destroyed on their worker thread. They may
/// own thread-affine COM resources and therefore need not implement Send.
pub trait ShellAccess {
    fn icon(&mut self, target: &ItemTarget, size: u32) -> AppResult<IconImage>;
    fn open(&mut self, target: &ItemTarget) -> AppResult<()>;
    fn rename(&mut self, _: &ItemTarget, _: &str) -> AppResult<ItemTarget> {
        Err("此 Shell 适配器不支持重命名".into())
    }
    fn desktop_items(&mut self) -> AppResult<Vec<Item>> {
        Ok(Vec::new())
    }
    fn desktop_layout(
        &mut self,
    ) -> AppResult<Vec<crate::domain::desktop_surface::NativeDesktopPosition>> {
        Err("此适配器不支持读取桌面布局".into())
    }
    fn position_desktop(&mut self, _: &[ItemTarget], _: (i32, i32)) -> AppResult<()> {
        Err("此适配器不支持原生桌面定位".into())
    }
}

/// Visibility of the system's desktop icons, independent of our box visibility.
/// An adapter must resolve its current target again after a desktop-host restart.
pub trait DesktopIcons {
    /// A timed-out recovery bridge cannot accept another operation. Adapters
    /// without a bridge remain usable after a reported native failure.
    fn healthy(&self) -> bool {
        true
    }
    fn visible(&self) -> AppResult<bool>;
    /// Retain the captured state before hiding, including after host recreation.
    fn hide(&mut self, original: bool) -> AppResult<()>;
    /// Disarm any recovery guard only after the original state is restored.
    fn restore(&mut self, original: bool) -> AppResult<()>;
}

/// Registration is read from the OS and only changed after a settings action.
pub trait StartupRegistration {
    fn enabled(&self) -> AppResult<bool>;
    fn set_enabled(&mut self, enabled: bool) -> AppResult<()>;
}
