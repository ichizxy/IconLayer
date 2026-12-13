//! Explorer remains the source of the exact visible namespace and positions.
//! This host neither inherits the fixture mutation permissions nor writes the view.
use crate::{
    Result,
    badge_settings::Appearances,
    desktop::{
        Area, Background, CatalogueError, ConfirmedRename, NativeEntry, NativePlacement,
        NativeView, Pidl, Profile, Raster,
    },
    host::{Entry, ExternalBinding, Host, Ids, observe_file, shell_identity},
    shell::{
        self, FolderDrag, MenuAccess, MenuContext, MenuPolicy, PropertiesCommand, Rename,
        background::explorer::ExplorerBackground,
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, POINT},
        Graphics::Imaging::*,
        System::{
            Com::*,
            SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER},
        },
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{PCWSTR, w},
};

pub(crate) type Inventory = Rc<RefCell<Vec<NativeEntry>>>;

pub(crate) fn preserve_confirmed_renames(
    current: &[NativeEntry],
    incoming: &mut [NativeEntry],
    now: Instant,
) {
    for row in current {
        let Some(change) = row.renamed.as_ref().filter(|change| now < change.until) else {
            continue;
        };
        // Explorer's view catches up asynchronously to SetNameOf. Prefer the
        // confirmed object over a stale old label / vanished old file, never
        // over a different file born at the old path or after the new one left.
        if incoming
            .iter()
            .any(|entry| entry.path == row.path && entry.name == row.name)
            || (row.filesystem && !matches!(row.path.try_exists(), Ok(true)))
        {
            continue;
        }
        let stale = incoming.iter_mut().find(|entry| {
            if !change.previous.contains(&entry.path) {
                return false;
            }
            !row.filesystem
                || entry.path == row.path
                || matches!(entry.path.try_exists(), Ok(false))
        });
        if let Some(entry) = stale {
            *entry = row.clone();
        }
    }
}

pub(crate) struct LiveHost {
    profile: ProfileSource,
    inventory: Inventory,
    external: RefCell<BTreeMap<PathBuf, ExternalBinding>>,
    area: Area,
    wic: IWICImagingFactory,
    product: bool,
    organizer_identity: bool,
    badges: Cell<Appearances>,
    controller: Option<HWND>,
    explorer_background: Option<Rc<ExplorerBackground>>,
    #[cfg(test)]
    pub(crate) open_calls: std::cell::Cell<usize>,
}

enum ProfileSource {
    Explorer(Rc<NativeView>),
    #[cfg(test)]
    Fixture,
}

impl LiveHost {
    pub fn new(
        native: Rc<NativeView>,
        inventory: Inventory,
        area: Area,
        product: bool,
    ) -> Result<Self> {
        Self::from_inventory(ProfileSource::Explorer(native), inventory, area, product)
    }

    #[cfg(test)]
    pub(crate) fn for_open_check(inventory: Inventory, area: Area, product: bool) -> Result<Self> {
        Self::from_inventory(ProfileSource::Fixture, inventory, area, product)
    }

    fn from_inventory(
        profile: ProfileSource,
        inventory: Inventory,
        area: Area,
        product: bool,
    ) -> Result<Self> {
        let wic =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        Ok(Self {
            profile,
            inventory,
            external: RefCell::new(BTreeMap::new()),
            area,
            wic,
            product,
            organizer_identity: false,
            badges: Cell::default(),
            controller: None,
            explorer_background: None,
            #[cfg(test)]
            open_calls: std::cell::Cell::new(0),
        })
    }

    pub(crate) fn with_organizer_identity(mut self, enabled: bool) -> Self {
        self.organizer_identity = enabled;
        self
    }

    pub(crate) fn with_controller(mut self, controller: HWND) -> Self {
        self.controller = Some(controller);
        self
    }

    pub(crate) fn with_explorer_background(
        mut self,
        background: Option<Rc<ExplorerBackground>>,
    ) -> Self {
        self.explorer_background = background;
        self
    }

    pub(crate) fn set_badges(&self, badges: Appearances) {
        self.badges.set(badges);
    }

    fn visible_shell_item(&self, path: &Path) -> Result<IShellItem> {
        if let Some(item) = self
            .inventory
            .borrow()
            .iter()
            .find(|row| row.path == path && self.area.contains(row.position))
            .map(|row| row.item.clone())
        {
            return Ok(item);
        }
        let binding = self
            .external
            .borrow()
            .get(path)
            .cloned()
            .ok_or("桌面项目已变更")?;
        if binding.filesystem && observe_file(path).map(|file| file.key) != binding.file_key {
            return Err("外部源已移走或更换；不会打开同名替代文件".into());
        }
        Ok(binding.item)
    }
    pub(crate) fn review_source(&self, path: &Path) -> Option<(bool, Appearances)> {
        self.inventory
            .borrow()
            .iter()
            .find(|row| row.path == path && self.area.contains(row.position))
            .map(|row| (row.filesystem, self.badges.get()))
    }

    pub(crate) fn item_icon(&self, path: &Path, size: i32) -> Result<Raster> {
        if let Some(binding) = self.external.borrow().get(path).cloned() {
            let item = self.visible_shell_item(path)?;
            return if binding.filesystem {
                shell::icon_with_appearance(path, size, &self.wic, self.badges.get())
                    .or_else(|_| shell::namespace_icon(path, &item, size, &self.wic))
            } else {
                shell::namespace_icon(path, &item, size, &self.wic)
            };
        }
        LiveItems::new(&self.inventory.borrow(), self.area, &self.wic)
            .with_badges(self.badges.get())
            .item_icon(path, size)
    }

    pub(crate) fn entries_from(
        &self,
        inventory: &[NativeEntry],
        icons: i32,
        ids: &mut Ids,
    ) -> Result<Vec<Entry>> {
        let items = LiveItems::new(inventory, self.area, &self.wic).with_badges(self.badges.get());
        if self.product {
            items.product_entries(ids, self.organizer_identity, |row, index, _| {
                items.catalogue_icon(row, icons, index)
            })
        } else {
            items.entries(icons, ids)
        }
    }

    /// Refresh metadata and identity for every row, but consult Shell for pixels
    /// only for new, replaced, or explicitly invalidated native entries.
    pub(crate) fn reconcile_entries(
        &self,
        inventory: &[NativeEntry],
        icons: i32,
        ids: &mut Ids,
        previous: &[Entry],
        dirty: &BTreeSet<PathBuf>,
        retained: &mut Vec<PathBuf>,
    ) -> Result<Vec<Entry>> {
        if !self.product {
            return self.entries_from(inventory, icons, ids);
        }
        let by_path: BTreeMap<_, _> = previous
            .iter()
            .filter(|row| row.external.is_none())
            .map(|row| (row.path.as_path(), row))
            .collect();
        let items = LiveItems::new(inventory, self.area, &self.wic).with_badges(self.badges.get());
        items.product_entries(ids, self.organizer_identity, |row, index, identity| {
            if !dirty.contains(&row.path)
                && let Some(old) = by_path.get(row.path.as_path())
                && &old.identity == identity
                && old.folder == row.folder
                && old.name == row.name
            {
                retained.push(row.path.clone());
                Ok(old.icon.clone())
            } else {
                items.catalogue_icon(row, icons, index)
            }
        })
    }

    pub(crate) fn badge_updates(
        &self,
        entries: &[Entry],
        size: i32,
        next: Appearances,
    ) -> Result<Vec<(usize, Raster)>> {
        let previous = self.badges.get();
        let inventory = self.inventory.borrow();
        let source = LiveItems::new(&inventory, self.area, &self.wic).with_badges(next);
        let rows: BTreeMap<_, _> = source
            .visible()
            .filter(|row| row.filesystem && shell::badge_change_affects(&row.path, previous, next))
            .map(|row| (row.path.as_path(), row))
            .collect();
        let mut updates = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if let Some(row) = rows.get(entry.path.as_path()) {
                let raster = source.entry_icon(row, size)?;
                if (raster.width, raster.height, &raster.bytes)
                    != (entry.icon.width, entry.icon.height, &entry.icon.bytes)
                {
                    updates.push((index, raster));
                }
            }
        }
        Ok(updates)
    }
}

/// The per-monitor inventory and raster policy. A full read and a targeted
/// read differ only in which entries they visit, not in how each is rendered.
pub(crate) struct LiveItems<'a> {
    inventory: &'a [NativeEntry],
    area: Area,
    wic: &'a IWICImagingFactory,
    badges: Appearances,
}

impl<'a> LiveItems<'a> {
    pub(crate) fn new(
        inventory: &'a [NativeEntry],
        area: Area,
        wic: &'a IWICImagingFactory,
    ) -> Self {
        Self {
            inventory,
            area,
            wic,
            badges: Appearances::default(),
        }
    }

    fn with_badges(mut self, badges: Appearances) -> Self {
        self.badges = badges;
        self
    }

    fn visible(&self) -> impl Iterator<Item = &NativeEntry> {
        self.inventory
            .iter()
            .filter(|row| self.area.contains(row.position))
    }

    pub(crate) fn item_icon(&self, path: &Path, size: i32) -> Result<Raster> {
        let row = self
            .visible()
            .find(|row| row.path == path)
            .ok_or("桌面项目已变更")?;
        self.entry_icon(row, size)
    }

    pub(crate) fn entries(&self, icons: i32, ids: &mut Ids) -> Result<Vec<Entry>> {
        self.visible()
            .enumerate()
            .map(|(index, row)| {
                Ok(Entry {
                    id: ids.id(&row.path),
                    identity: shell_identity(&row.path),
                    path: row.path.clone(),
                    name: row.name.clone(),
                    folder: row.folder,
                    icon: self.catalogue_icon(row, icons, index)?,
                    native_position: Some(row.position),
                    native_order: None,
                    external: None,
                })
            })
            .collect()
    }

    fn product_entries(
        &self,
        ids: &mut Ids,
        stable_identity: bool,
        mut raster: impl FnMut(&NativeEntry, usize, &organizer::ItemId) -> Result<Raster>,
    ) -> Result<Vec<Entry>> {
        // Render IDs are still the existing per-session Shell binding. The
        // layout may retain the underlying local object across a rename.
        self.visible()
            .enumerate()
            .map(|(index, row)| {
                let identity = if stable_identity && row.filesystem {
                    ids.identity(&row.path, observe_file(&row.path))
                } else {
                    shell_identity(&row.path)
                };
                Ok(Entry {
                    id: ids.projected(&shell_identity(&row.path)),
                    icon: raster(row, index, &identity)?,
                    identity,
                    path: row.path.clone(),
                    name: row.name.clone(),
                    folder: row.folder,
                    native_position: Some(row.position),
                    // The filtered catalogue preserves IFolderView enumeration order.
                    // A retained rename is not yet a confirmed binding at that rank.
                    native_order: row.renamed.is_none().then_some(index),
                    external: None,
                })
            })
            .collect()
    }
    fn catalogue_icon(&self, row: &NativeEntry, size: i32, index: usize) -> Result<Raster> {
        self.entry_icon(row, size).map_err(|error| {
            if let Some(error) = error.downcast_ref::<windows::core::Error>() {
                CatalogueError::windows("icon-raster", Some(index as i32), error.clone()).into()
            } else {
                CatalogueError::invariant("icon-raster", Some(index as i32), false).into()
            }
        })
    }
    fn entry_icon(&self, row: &NativeEntry, size: i32) -> Result<Raster> {
        shell::catalogue_image(
            &row.path,
            size,
            self.wic,
            self.badges,
            row.filesystem,
            || Ok(row.item.clone()),
        )
    }
}

fn restricted_open(item: &NativeEntry) -> bool {
    if !item.filesystem {
        // Only built-in navigable namespace folders, never arbitrary verbs
        // exported by Control Panel, third-party extensions, or protocol links.
        let id = item.path.to_string_lossy();
        return item.folder
            && [
                "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", // This PC
                "::{645FF040-5081-101B-9F08-00AA002F954E}", // Recycle Bin
                "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}", // Network
            ]
            .iter()
            .any(|known| id.eq_ignore_ascii_case(known));
    }
    if !item.path.is_absolute() {
        return false;
    }
    let Ok(m) = std::fs::symlink_metadata(&item.path) else {
        return false;
    };
    if m.file_attributes() & (0x400 | 0x1000) != 0 {
        return false;
    } // reparse / offline
    item.folder && m.is_dir()
        || m.is_file()
            && item.path.extension().is_some_and(|ext| {
                [
                    "txt", "pdf", "png", "jpg", "jpeg", "bmp", "gif", "webp", "ico",
                ]
                .iter()
                .any(|v| ext.eq_ignore_ascii_case(v))
            })
}

impl Host for LiveHost {
    fn transfer_item(&self, path: &Path) -> Result<IShellItem> {
        if !self.product {
            return Err("原型不执行外部拖放".into());
        }
        self.visible_shell_item(path)
    }

    fn read_external(
        &self,
        incoming: shell::drag_drop::ShellItem,
        size: i32,
        ids: &mut Ids,
    ) -> Result<Entry> {
        if !self.product {
            return Err("原型不添加外部项目".into());
        }
        let shell::drag_drop::ShellItem {
            item,
            path,
            filesystem,
        } = incoming;
        let attrs = unsafe { item.GetAttributes(SFGAO_FOLDER | SFGAO_FILESYSTEM)? };
        if attrs.contains(SFGAO_FILESYSTEM) != filesystem {
            return Err("Shell 项目类型已经变化".into());
        }
        let witness = if filesystem {
            Some(observe_file(&path).ok_or("外部文件当前不可验证；未添加引用")?)
        } else {
            None
        };
        let file_key = witness.as_ref().map(|file| file.key.clone());
        let identity = if filesystem {
            ids.identity(&path, witness)
        } else {
            shell_identity(&path)
        };
        let icon = if filesystem {
            shell::icon_with_appearance(&path, size, &self.wic, self.badges.get())
                .or_else(|_| shell::namespace_icon(&path, &item, size, &self.wic))?
        } else {
            shell::namespace_icon(&path, &item, size, &self.wic)?
        };
        let name = unsafe {
            use windows::Win32::System::Com::CoTaskMemFree;
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY)?;
            let label = name.to_string();
            CoTaskMemFree(Some(name.0.cast()));
            label?
        };
        Ok(Entry {
            id: ids.projected(&shell_identity(&path)),
            identity,
            path,
            name,
            folder: attrs.contains(SFGAO_FOLDER),
            icon,
            native_position: None,
            native_order: None,
            external: Some(ExternalBinding {
                item,
                filesystem,
                file_key,
            }),
        })
    }

    fn install_external(&self, entries: &[Entry]) {
        *self.external.borrow_mut() = entries
            .iter()
            .filter_map(|entry| {
                entry
                    .external
                    .as_ref()
                    .map(|binding| (entry.path.clone(), binding.clone()))
            })
            .collect();
    }
    fn reveal(&self, path: &Path) -> Result<()> {
        shell::show_in_folder(&self.visible_shell_item(path)?)
    }
    fn decorate_art(&self, path: &Path, raster: &mut Raster) {
        if path.is_absolute() {
            shell::apply_known_badges(path, &self.wic, self.badges.get(), raster);
        }
    }
    fn organizer_identity(&self, path: &Path, ids: &mut Ids) -> organizer::ItemId {
        let filesystem = self.organizer_identity
            && self
                .inventory
                .borrow()
                .iter()
                .any(|row| row.path == path && row.filesystem);
        if filesystem
            || self
                .external
                .borrow()
                .get(path)
                .is_some_and(|binding| binding.filesystem)
        {
            ids.identity(path, observe_file(path))
        } else {
            shell_identity(path)
        }
    }
    fn desktop_controller(&self) -> Option<HWND> { self.controller }
    fn desktop_directory(&self) -> Result<Option<PathBuf>> {
        // Preflight builds the same hidden OLE targets as takeover. A preview
        // or a private fixture never resolves the user's Desktop directory.
        if self.product && matches!(self.profile, ProfileSource::Explorer(_)) {
            return crate::desktop::known_folder_path(&FOLDERID_Desktop).map(Some);
        }
        Ok(None)
    }
    fn is_live(&self) -> bool {
        true
    }
    fn native_placement(&self) -> NativePlacement {
        match &self.profile {
            ProfileSource::Explorer(native) => native.placement(),
            #[cfg(test)]
            ProfileSource::Fixture => NativePlacement::default(),
        }
    }
    fn profile(&self, area: Area, dpi: u32) -> Result<Profile> {
        match &self.profile {
            ProfileSource::Explorer(native) => native.profile(area, dpi),
            #[cfg(test)]
            ProfileSource::Fixture => {
                let mut profile = Profile::standalone(area, dpi);
                profile.limits.single_click = false;
                Ok(profile)
            }
        }
    }
    fn background(&self, _: Area) -> Result<Background> {
        Ok(Background::transparent())
    }
    fn item_paths(&self) -> Result<Vec<PathBuf>> {
        Ok(self
            .inventory
            .borrow()
            .iter()
            .filter(|row| self.area.contains(row.position))
            .map(|row| row.path.clone())
            .collect())
    }
    fn entries(&self, icons: i32, ids: &mut Ids) -> Result<Vec<Entry>> {
        self.entries_from(&self.inventory.borrow(), icons, ids)
    }
    fn folder_icon(&self, path: &Path, size: i32) -> Result<Raster> {
        if !self
            .inventory
            .borrow()
            .iter()
            .any(|row| row.path == path && row.folder && row.filesystem && restricted_open(row))
        {
            return Err("桌面目录已变更".into());
        }
        self.item_icon(path, size)
    }
    fn menu(&self, window: HWND, paths: Option<&[PathBuf]>) -> Result<MenuContext> {
        let Some(paths) = paths else {
            return Ok(MenuContext::Native(shell::background_menu(window)?));
        };
        if let [path] = paths {
            return Ok(MenuContext::Native(shell::desktop_item_menu(
                window,
                &self.visible_shell_item(path)?,
            )?));
        }
        {
            let inventory = self.inventory.borrow();
            let selection = paths
                .iter()
                .map(|path| {
                    inventory
                        .iter()
                        .find(|row| &row.path == path && self.area.contains(row.position))
                        .map(|row| row.desktop_pidl.0.cast_const())
                        .filter(|&child| shell::single_child(child))
                })
                .collect::<Option<Vec<_>>>();
            if let Some(selection) = selection {
                return Ok(MenuContext::Native(shell::desktop_selection_menu(
                    window, &selection,
                )?));
            }
        }
        let items = paths
            .iter()
            .map(|path| self.visible_shell_item(path))
            .collect::<Result<Vec<_>>>()?;
        MenuContext::exact_selection(window, &items)
    }
    fn menu_policy(&self, paths: Option<&[PathBuf]>) -> MenuPolicy {
        match (self.product, paths) {
            (true, Some(paths)) => MenuPolicy::NativeItems {
                can_rename: matches!(paths, [path] if self.visible_shell_item(path).is_ok_and(|item| shell::can_rename(&item))),
            },
            (true, None) => MenuPolicy::NativeBackground,
            _ => MenuPolicy::Restricted(self.menu_access(paths)),
        }
    }
    fn delegate_background_menu(&self, point: POINT) -> Result<bool> {
        let Some(background) = &self.explorer_background else {
            return Ok(false);
        };
        let work = self.area.work;
        if !(work.left..work.right).contains(&point.x)
            || !(work.top..work.bottom).contains(&point.y)
        {
            return Err("背景菜单位置已不在当前工作区".into());
        }
        background.show(point)?;
        Ok(true)
    }
    fn rename_item(&self, window: HWND, path: &Path, anchor: crate::shell::LabelAnchor) -> Result<Option<Rename>> {
        if !self.product {
            return Err("仅正式桌面支持重命名".into());
        }
        shell::rename(window, &self.visible_shell_item(path)?, anchor)
    }
    fn retain_renamed_id(
        &self,
        ids: &mut Ids,
        before: &Path,
        result: &Rename,
        id: usize,
    ) -> Result<()> {
        let external_before = self.external.borrow().get(before).cloned();
        if let Some(mut binding) = external_before {
            ids.rekey_projected(&shell_identity(before), shell_identity(&result.path), id)?;
            binding.item = result.item.clone();
            let mut external = self.external.borrow_mut();
            external.remove(before);
            external.insert(result.path.clone(), binding);
            return Ok(());
        }
        let desktop_pidl = result.desktop_pidl().unwrap_or(Pidl(std::ptr::null_mut()));
        {
            let mut inventory = self.inventory.borrow_mut();
            if before != result.path && inventory.iter().any(|row| row.path == result.path) {
                return Err("改名结果与另一桌面项目重叠；请刷新桌面".into());
            }
            let row = inventory
                .iter_mut()
                .find(|row| row.path == before && self.area.contains(row.position))
                .ok_or("改名时原项目已离开工作区；请刷新桌面")?;
            ids.rekey_projected(&shell_identity(before), shell_identity(&result.path), id)?;
            // The next right-click uses the object returned by SetNameOf,
            // not the old path or a different item found with the new name.
            row.path.clone_from(&result.path);
            row.name.clone_from(&result.name);
            row.item = result.item.clone();
            row.desktop_pidl = Rc::new(desktop_pidl);
            let now = Instant::now();
            let mut previous = row
                .renamed
                .take()
                .filter(|change| now < change.until)
                .map_or_else(Vec::new, |change| change.previous);
            previous.push(before.to_owned());
            row.renamed = Some(ConfirmedRename {
                previous,
                until: now + Duration::from_secs(2),
            });
        }
        // Rebind Win32 watchers and load the new icon in the ordinary
        // catalogue refresh, rather than enumerating from inside a command.
        // Native rename notifications remain active if posting fails.
        let _ = self.refresh_background();
        Ok(())
    }
    fn refresh_background(&self) -> Result<()> {
        shell::background::request_refresh(self.controller.ok_or("当前桌面无法刷新")?)
    }
    fn menu_access(&self, paths: Option<&[PathBuf]>) -> MenuAccess {
        MenuAccess {
            open: paths.is_some_and(|paths| {
                paths.len() == 1
                    && self
                        .inventory
                        .borrow()
                        .iter()
                        .any(|row| row.path == paths[0] && restricted_open(row))
            }),
            properties: false,
        }
    }
    fn open(&self, window: HWND, paths: &[PathBuf]) -> Result<()> {
        #[cfg(test)]
        self.open_calls.set(self.open_calls.get() + 1);
        let [path] = paths else {
            return Err("真实桌面一次只打开一个项目".into());
        };
        if self.product {
            // Only the selected item from this live layer's Shell inventory.
            // Let Windows resolve links, default apps and system prompts.
            return shell::open_default_item(window, &self.visible_shell_item(path)?);
        }
        let inventory = self.inventory.borrow();
        let row = inventory
            .iter()
            .find(|row| row.path == *path && restricted_open(row))
            .ok_or("此项目未纳入真实桌面接管的安全打开范围")?;
        if !row.filesystem {
            let item = row.item.clone();
            drop(inventory);
            return shell::open_namespace(window, &item);
        }
        let name = shell::wide(&row.path);
        drop(inventory);
        let result = unsafe {
            ShellExecuteW(
                Some(window),
                w!("open"),
                PCWSTR(name.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize <= 32 {
            return Err("Windows Shell 无法打开此项目".into());
        }
        Ok(())
    }
    fn properties(
        &self,
        _: HWND,
        _: &[PathBuf],
        _: &IContextMenu,
        _: PropertiesCommand,
        _: POINT,
    ) -> Result<()> {
        Err("真实桌面接管不打开可修改用户文件的属性页".into())
    }
    fn drag(&self, _: HWND, _: &[PathBuf], _: &Path) -> Result<FolderDrag> {
        Err("真实桌面接管仅允许在会话内重新排布".into())
    }
}

#[cfg(test)]
mod rename_handoff_tests {
    use super::*;

    #[test]
    fn preserve_confirmed_name_through_stale_explorer_roster_only() {
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
        let root = crate::fixture::Fixture::standalone().unwrap().root;
        let old = root.join("03 备忘.txt");
        let new = root.join("06 改名.txt");
        let now = Instant::now();
        unsafe { OleInitialize(None).unwrap() };
        {
            let make = |path: &Path| {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let path_w = shell::wide(path);
                let item =
                    unsafe { SHCreateItemFromParsingName(PCWSTR(path_w.as_ptr()), None).unwrap() };
                NativeEntry {
                    path: path.to_owned(),
                    name,
                    item,
                    desktop_pidl: Rc::new(Pidl(std::ptr::null_mut())),
                    position: crate::input::Point { x: 10, y: 20 },
                    folder: false,
                    filesystem: true,
                    renamed: None,
                }
            };
            let stale = make(&old);
            std::fs::rename(&old, &new).unwrap();
            let acknowledgement = make(&new);
            let mut renamed = acknowledgement.clone();
            renamed.renamed = Some(ConfirmedRename {
                previous: vec![old.clone()],
                until: now + Duration::from_secs(2),
            });
            let mut delayed = [stale.clone()];
            preserve_confirmed_renames(std::slice::from_ref(&renamed), &mut delayed, now);
            assert_eq!(delayed[0].path, new);
            assert!(delayed[0].renamed.is_some());

            let mut acknowledged = [acknowledgement];
            preserve_confirmed_renames(std::slice::from_ref(&renamed), &mut acknowledged, now);
            assert!(acknowledged[0].renamed.is_none());

            let mut expired = [stale];
            preserve_confirmed_renames(
                std::slice::from_ref(&renamed),
                &mut expired,
                now + Duration::from_secs(2),
            );
            assert_eq!(expired[0].path, old);

            std::fs::write(&old, "new file with old name").unwrap();
            let mut replacement = [make(&old)];
            preserve_confirmed_renames(&[renamed], &mut replacement, now);
            assert_eq!(replacement[0].path, old);
            assert!(replacement[0].renamed.is_none());
        }
        unsafe { OleUninitialize() };
    }
}
