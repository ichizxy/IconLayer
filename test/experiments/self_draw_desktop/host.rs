//! Data and Shell permissions supplied by the preview or Explorer host.
use crate::{
    Result,
    desktop::{Area, Background, Profile, Raster},
    input::Point,
    shell::{FolderDrag, MenuAccess, PropertiesCommand},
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

#[derive(Default)]
pub(crate) struct Ids {
    seen: BTreeMap<PathBuf, usize>,
    projected: BTreeMap<organizer::ItemId, usize>,
    next: usize,
}

impl Ids {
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
