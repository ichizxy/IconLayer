//! Data and Shell permissions supplied by the preview or Explorer host.
use crate::{
    Result,
    desktop::{Area, Background, NativePlacement, Profile, Raster},
    input::Point,
    shell::{FolderDrag, MenuAccess, MenuContext, MenuPolicy, PropertiesCommand, Rename},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::Shell::{IContextMenu, IShellItem},
};

#[derive(Clone)]
pub(crate) struct Entry {
    pub id: usize,
    pub identity: organizer::ItemId,
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
    pub icon: Raster,
    pub native_position: Option<Point>,
    /// Relative order of this binding in the current native desktop view.
    pub native_order: Option<usize>,
    pub external: Option<ExternalBinding>,
}

#[derive(Clone)]
pub(crate) struct ExternalBinding {
    pub item: IShellItem,
    pub filesystem: bool,
    pub file_key: Option<organizer::ItemId>,
}
pub(crate) fn shell_identity(path: &Path) -> organizer::ItemId {
    use std::{fmt::Write, os::windows::ffi::OsStrExt};
    let mut key = String::from("shell:");
    for unit in path.as_os_str().encode_wide() {
        let _ = write!(key, "{unit:04x}");
    }
    organizer::ItemId::new(key)
}

#[derive(Clone)]
pub(crate) struct FileObservation {
    pub(crate) key: organizer::ItemId,
    links: u32,
}

/// Reading a witness does not establish ownership of a hard-linked name.
pub(crate) fn observe_file(path: &Path) -> Option<FileObservation> {
    use std::{
        fs::OpenOptions,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        path::{Component, Prefix},
    };
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};
    if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info).ok()?;
    }
    if info.dwFileAttributes & (0x400 | 0x1000) != 0
        || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0)
    {
        return None;
    }
    Some(FileObservation {
        links: info.nNumberOfLinks,
        key: file_information_key(&info),
    })
}

pub(crate) fn file_information_key(
    info: &windows::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION,
) -> organizer::ItemId {
    organizer::ItemId::new(format!(
        "file:{:08x}:{:08x}{:08x}:{:08x}{:08x}",
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.ftCreationTime.dwHighDateTime,
        info.ftCreationTime.dwLowDateTime
    ))
}

pub(crate) trait Host {
    fn picker_root(&self) -> Option<&Path> {
        None
    }
    fn read_external(
        &self,
        _: crate::shell::drag_drop::ShellItem,
        _: i32,
        _: &mut Ids,
    ) -> Result<Entry> {
        Err("当前视图不能添加外部项目".into())
    }
    fn install_external(&self, _: &[Entry]) {}
    fn transfer_item(&self, _: &Path) -> Result<IShellItem> {
        Err("当前视图不能执行实际拖放".into())
    }
    fn allow_art_source(&self, _: &Path) -> Result<()> {
        Ok(())
    }
    fn decorate_art(&self, _: &Path, _: &mut Raster) {}
    fn reveal(&self, _: &Path) -> Result<()> {
        Err("当前视图不能打开项目所在位置".into())
    }
    fn organizer_identity(&self, path: &Path, _: &mut Ids) -> organizer::ItemId {
        shell_identity(path)
    }
    fn desktop_controller(&self) -> Option<HWND> { None }
    /// Only the live product supplies a physical wallpaper target.
    /// Model previews never resolve a personal desktop.
    fn desktop_directory(&self) -> Result<Option<PathBuf>> { Ok(None) }
    fn is_live(&self) -> bool {
        false
    }
    fn native_placement(&self) -> NativePlacement {
        NativePlacement::default()
    }
    fn profile(&self, area: Area, dpi: u32) -> Result<Profile>;
    fn background(&self, area: Area) -> Result<Background>;
    fn item_paths(&self) -> Result<Vec<PathBuf>>;
    fn entries(&self, icons: i32, ids: &mut Ids) -> Result<Vec<Entry>>;
    fn folder_icon(&self, path: &Path, size: i32) -> Result<Raster>;
    fn menu(&self, window: HWND, paths: Option<&[PathBuf]>) -> Result<MenuContext>;
    fn menu_access(&self, paths: Option<&[PathBuf]>) -> MenuAccess;
    /// True means the background action is handled by its external owner,
    /// including when a second request is suppressed during an open menu.
    fn delegate_background_menu(&self, _: POINT) -> Result<bool> {
        Ok(false)
    }
    fn menu_policy(&self, paths: Option<&[PathBuf]>) -> MenuPolicy {
        MenuPolicy::Restricted(self.menu_access(paths))
    }
    fn rename_item(&self, _: HWND, _: &Path, _: crate::shell::LabelAnchor) -> Result<Option<Rename>> {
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
    origins: BTreeMap<organizer::ItemId, (organizer::ItemId, Option<organizer::ItemId>)>,
    retired_names: std::collections::BTreeSet<organizer::ItemId>,
}

impl Ids {
    pub(crate) fn displayed_file_key<'a>(
        &'a self,
        entry: &'a Entry,
    ) -> Option<&'a organizer::ItemId> {
        if let Some(external) = &entry.external {
            return external.file_key.as_ref();
        }
        let (identity, key) = self.origins.get(&shell_identity(&entry.path))?;
        (identity == &entry.identity)
            .then_some(key.as_ref())
            .flatten()
    }

    pub(crate) fn restore_origins(&mut self, layout: &organizer::LayoutState) {
        for (id, witness) in layout.origin_witnesses() {
            if witness.retired {
                self.retired_names.insert(witness.source_key.clone());
                continue;
            }
            self.origins.insert(
                witness.source_key.clone(),
                (id.clone(), witness.file_key.clone()),
            );
        }
    }

    pub(crate) fn origins<'a>(
        &'a self,
        entries: &'a [Entry],
    ) -> impl Iterator<Item = (organizer::ItemId, organizer::OriginWitness)> + 'a {
        entries.iter().filter_map(|entry| {
            let source_key = shell_identity(&entry.path);
            let (identity, file_key) = self.origins.get(&source_key)?;
            (entry.identity == *identity).then(|| {
                (
                    identity.clone(),
                    organizer::OriginWitness {
                        source_key,
                        file_key: file_key.clone(),
                        retired: false,
                    },
                )
            })
        })
    }

    pub(crate) fn retire_unverified_name(&mut self, before: &Path) -> Option<organizer::ItemId> {
        let source = shell_identity(before);
        let (id, key) = self.origins.get(&source)?;
        if key.is_some() {
            return None;
        }
        let id = id.clone();
        self.origins.remove(&source);
        self.retired_names.insert(source);
        Some(id)
    }
    pub(crate) fn rename_origin(&mut self, before: &Path, after: &Path) {
        let old = shell_identity(before);
        if let Some(known) = self.origins.remove(&old) {
            self.origins.insert(shell_identity(after), known);
        }
    }

    pub(crate) fn identity(
        &mut self,
        path: &Path,
        observed: Option<FileObservation>,
    ) -> organizer::ItemId {
        let source = shell_identity(path);
        let previous = self.origins.get(&source);
        let Some(file) = observed else {
            // A path-only observation is tentative, not evidence of a
            // replacement. Preserve the same key when attributes recover.
            let effective = if self.retired_names.contains(&source) {
                use std::time::{SystemTime, UNIX_EPOCH};
                let nonce = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                organizer::ItemId::new(format!("unverified:{}:{nonce:032x}", source.as_str()))
            } else {
                source.clone()
            };
            return self
                .origins
                .entry(source)
                .or_insert((effective, None))
                .0
                .clone();
        };
        if let Some((id, file_key)) = previous
            && (file_key.is_none() || file_key.as_ref() == Some(&file.key))
        {
            let id = id.clone();
            self.origins.insert(source, (id.clone(), Some(file.key)));
            return id;
        }
        let id = if file.links == 1 {
            self.origins
                .values()
                .find(|(id, witness)| {
                    !id.as_str().starts_with("link:") && witness.as_ref() == Some(&file.key)
                })
                .map(|(id, _)| id.clone())
                .unwrap_or_else(|| file.key.clone())
        } else {
            organizer::ItemId::new(format!("link:{}:{}", file.key.as_str(), source.as_str()))
        };
        self.origins.insert(source, (id.clone(), Some(file.key)));
        id
    }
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

    pub(crate) fn carry_renamed_binding(
        &mut self,
        before: &Path,
        after: &Path,
        retained: usize,
        temporary: usize,
    ) {
        if self.seen.get(after) == Some(&temporary) {
            self.seen.remove(before);
            self.seen.insert(after.to_owned(), retained);
        } else {
            let key = shell_identity(after);
            if self.projected.get(&key) == Some(&temporary) {
                self.projected.remove(&shell_identity(before));
                self.projected.insert(key, retained);
            }
        }
    }
    /// Retire the render number when a newly observed object reused this
    /// pathname. A retained selection must never activate the replacement.
    pub(crate) fn replace_render_binding(&mut self, path: &Path, before: usize) -> usize {
        let binding = self
            .seen
            .get_mut(path)
            .filter(|id| **id == before)
            .or_else(|| {
                self.projected
                    .get_mut(&shell_identity(path))
                    .filter(|id| **id == before)
            });
        if let Some(binding) = binding {
            *binding = self.next;
            self.next += 1;
            *binding
        } else {
            before
        }
    }

    pub fn projected(&mut self, item: &organizer::ItemId) -> usize {
        *self.projected.entry(item.clone()).or_insert_with(|| {
            let id = self.next;
            self.next += 1;
            id
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use organizer::{BoxId, CatalogItem, Command, Home, Organizer};
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn tentative_same_name_keeps_the_identity_when_first_file_attributes_arrive()
    -> crate::Result<()> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = std::env::temp_dir().join(format!(
            "desktop-tentative-{}-{nonce}.txt",
            std::process::id()
        ));
        fs::write(&path, "known later")?;
        let mut ids = Ids::default();
        let tentative = ids.identity(&path, None);
        assert!(tentative.as_str().starts_with("shell:"));
        let mut organizer = Organizer::from_catalog([CatalogItem {
            id: tentative.clone(),
            label: "Project".into(),
            source: path.clone(),
        }])?;
        organizer.apply(Command::CreateBox {
            id: BoxId(1),
            title: "待验证".into(),
        })?;
        organizer.apply(Command::Place {
            item: tentative.clone(),
            home: Home::Box(BoxId(1)),
        })?;
        organizer.remember_origins([(
            tentative.clone(),
            organizer::OriginWitness {
                source_key: shell_identity(&path),
                file_key: None,
                retired: false,
            },
        )]);
        let mut restart = Ids::default();
        restart.restore_origins(organizer.layout());
        assert_eq!(ids.identity(&path, observe_file(&path)), tentative);
        assert_eq!(restart.identity(&path, observe_file(&path)), tentative);
        assert_eq!(organizer.snapshot().items[0].home, Home::Box(BoxId(1)));
        fs::remove_file(path)?;
        Ok(())
    }
    #[test]
    fn retained_project_survives_real_hardlinks_missing_witness_and_restart() -> crate::Result<()> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root =
            std::env::temp_dir().join(format!("desktop-identity-{}-{nonce}", std::process::id()));
        fs::create_dir(&root)?;
        let desktop = root.join("managed");
        fs::create_dir(&desktop)?;
        let original = desktop.join("original.txt");
        let other = root.join("outside.txt");
        fs::write(&original, "same on-disk object")?;
        let mut ids = Ids::default();
        let previous = ids.identity(&original, observe_file(&original));
        assert!(previous.as_str().starts_with("file:"));
        let mut model = Organizer::from_catalog([CatalogItem {
            id: previous.clone(),
            label: "original".into(),
            source: original.clone(),
        }])?;
        model.apply(Command::CreateBox {
            id: BoxId(1),
            title: "不丢归属".into(),
        })?;
        model.apply(Command::Place {
            item: previous.clone(),
            home: Home::Box(BoxId(1)),
        })?;
        let file = observe_file(&original).unwrap();
        model.remember_origins([(
            previous.clone(),
            organizer::OriginWitness {
                source_key: shell_identity(&original),
                file_key: Some(file.key.clone()),
                retired: false,
            },
        )]);
        fs::hard_link(&original, &other)?;
        assert_eq!(observe_file(&original).unwrap().links, 2);
        assert_eq!(ids.identity(&original, observe_file(&original)), previous);
        assert_eq!(ids.identity(&original, None), previous);
        assert_ne!(ids.identity(&other, observe_file(&other)), previous);
        let mut restarted = Ids::default();
        restarted.restore_origins(model.layout());
        assert_eq!(
            restarted.identity(&original, observe_file(&original)),
            previous
        );
        assert_ne!(restarted.identity(&other, observe_file(&other)), previous);
        fs::remove_file(&original)?;
        fs::write(&original, "verified replacement")?;
        let replacement = restarted.identity(&original, observe_file(&original));
        assert_ne!(replacement, previous);
        model.update_catalog([CatalogItem {
            id: replacement,
            label: "replacement".into(),
            source: original.clone(),
        }])?;
        assert_eq!(model.snapshot().items[0].home, Home::Desktop);
        assert_eq!(model.snapshot().boxes[0].members, [previous]);
        fs::remove_file(original)?;
        fs::remove_file(other)?;
        fs::remove_dir(desktop)?;
        fs::remove_dir(root)?;
        Ok(())
    }
}
