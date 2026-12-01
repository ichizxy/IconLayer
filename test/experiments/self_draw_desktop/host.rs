//! Data and Shell permissions supplied by the preview or Explorer host.
use crate::{
    Result,
    desktop::{Area, Background, Profile, Raster},
    input::Point,
    shell::{FolderDrag, MenuAccess, MenuPolicy, PropertiesCommand, Rename},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::Shell::IContextMenu,
};

pub(crate) struct Entry {
    pub id: usize,
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
    pub icon: Raster,
    pub native_position: Option<Point>,
}

pub(crate) trait Host {
    fn is_live(&self) -> bool {
        false
    }
    fn profile(&self, area: Area, dpi: u32) -> Result<Profile>;
    fn background(&self, area: Area) -> Result<Background>;
    fn item_paths(&self) -> Result<Vec<PathBuf>>;
    fn entries(&self, icons: i32, ids: &mut Ids) -> Result<Vec<Entry>>;
    fn folder_icon(&self, path: &Path, size: i32) -> Result<Raster>;
    fn menu(&self, window: HWND, paths: Option<&[PathBuf]>) -> Result<IContextMenu>;
    fn menu_access(&self, paths: Option<&[PathBuf]>) -> MenuAccess;
    /// True means the background action is handled by its external owner,
    /// including when a second request is suppressed during an open menu.
    fn delegate_background_menu(&self, _: POINT) -> Result<bool> {
        Ok(false)
    }
    fn menu_policy(&self, paths: Option<&[PathBuf]>) -> MenuPolicy {
        MenuPolicy::Restricted(self.menu_access(paths))
    }
    fn rename_item(&self, _: HWND, _: &Path) -> Result<Option<Rename>> {
        Err("当前视图不提供重命名".into())
    }
    fn retain_renamed_id(
        &self,
        ids: &mut Ids,
        before: &Path,
        result: &Rename,
        id: usize,
    ) -> Result<()> {
        Ids::rekey(&mut ids.seen, before, result.path.clone(), id)
    }
    fn refresh_background(&self) -> Result<()> {
        Err("当前视图不提供桌面刷新".into())
    }
    fn properties(
        &self,
        window: HWND,
        paths: &[PathBuf],
        menu: &IContextMenu,
        command: PropertiesCommand,
        point: POINT,
    ) -> Result<()>;
    fn open(&self, window: HWND, paths: &[PathBuf]) -> Result<()>;
    fn drag(&self, window: HWND, paths: &[PathBuf], folder: &Path) -> Result<FolderDrag>;
}

#[derive(Clone, Default)]
pub(crate) struct Ids {
    seen: BTreeMap<PathBuf, usize>,
    projected: BTreeMap<organizer::ItemId, usize>,
    next: usize,
}

impl Ids {
    pub(crate) fn rekey<K, Q>(
        keys: &mut BTreeMap<K, usize>,
        before: &Q,
        after: K,
        id: usize,
    ) -> Result<()>
    where
        K: Ord + std::borrow::Borrow<Q>,
        Q: Ord + ?Sized,
    {
        if keys.get(before) != Some(&id) {
            return Err("重命名结果不对应原选定项目".into());
        }
        keys.remove(before);
        keys.insert(after, id);
        Ok(())
    }

    pub(crate) fn rekey_projected(
        &mut self,
        before: &organizer::ItemId,
        after: organizer::ItemId,
        id: usize,
    ) -> Result<()> {
        Self::rekey(&mut self.projected, before, after, id)
    }
    pub fn id(&mut self, path: &Path) -> usize {
        if let Some(&id) = self.seen.get(path) {
            return id;
        }
        let id = self.next;
        self.next += 1;
        self.seen.insert(path.to_owned(), id);
        id
    }

    pub fn projected(&mut self, item: &organizer::ItemId) -> usize {
        *self.projected.entry(item.clone()).or_insert_with(|| {
            let id = self.next;
            self.next += 1;
            id
        })
    }
}
