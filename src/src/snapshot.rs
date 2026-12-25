//! Preserve layout by identity across asynchronous Shell and file changes.
//! No live directory is ever queried for an isolated window.
#[cfg(test)]
mod layout_tests;
mod listing;
mod source;
use crate::{AppResult, Item, fixture, model::reconcile, shell};
pub(crate) use listing::Listing;
pub use source::{Entry, Source, Visibility};
use std::{
    ffi::{OsStr, OsString},
    fs,
    path::Path,
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::Threading::WaitForSingleObject,
        UI::{Shell::*, WindowsAndMessaging::WM_APP},
    },
    core::{HSTRING, PCWSTR},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Identity {
    File(u64, [u8; 16]),
    Legacy(u32, u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    id: Identity,
    created: FILETIME,
    written: FILETIME,
    attributes: u32,
    size: u64,
}

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

impl Stamp {
    // Cross-process rendezvous is scoped to this executable on disk, not
    // merely its path or the crate version shared by development builds.
    pub(crate) fn recovery_identity(self) -> String {
        let file = match self.id {
            Identity::File(volume, id) => format!("f{volume:016x}{:032x}", u128::from_le_bytes(id)),
            Identity::Legacy(volume, hi, lo) => format!("l{volume:08x}{hi:08x}{lo:08x}"),
        };
        format!(
            "{file}.{:016x}.{:016x}.{:016x}",
            ticks(self.created),
            ticks(self.written),
            self.size
        )
    }

    pub(crate) fn folder_identity(self) -> String {
        let file = match self.id {
            Identity::File(volume, id) => format!("f{volume:016x}{:032x}", u128::from_le_bytes(id)),
            Identity::Legacy(volume, hi, lo) => format!("l{volume:08x}{hi:08x}{lo:08x}"),
        };
        format!("{file}.{:016x}", ticks(self.created))
    }

    fn file_key(&self) -> reconcile::File<&Identity> {
        reconcile::File {
            id: &self.id,
            created: ticks(self.created),
        }
    }

    pub fn same_file(&self, other: &Self) -> bool {
        self.file_key() == other.file_key()
    }
    pub fn is_directory(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }
    /// Only the 64-bit file references used by the NTFS journal are
    /// reusable across sessions. Other volumes use a live-only scan.
    pub(crate) fn directory_key(self) -> Option<[u64; 3]> {
        let (volume, index) = match self.id {
            Identity::File(volume, id) => (volume, u64::try_from(u128::from_le_bytes(id)).ok()?),
            Identity::Legacy(volume, hi, lo) => {
                (u64::from(volume), (u64::from(hi) << 32) | u64::from(lo))
            }
        };
        Some([volume, index, ticks(self.created)])
    }

    pub(crate) fn local_attributes(attributes: u32) -> bool {
        !source::deferred(attributes)
    }
    pub fn local(&self) -> bool {
        Self::local_attributes(self.attributes)
    }
}

/// A click or a modal menu owns the displayed object's identity, not
/// permission to operate on whatever next appears at its path.
#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub source: OsString,
    pub version: Option<Stamp>,
    // A hard link in a replacement root can have the original file's ID.
    parent: Option<std::sync::Arc<Bound>>,
    blocked: bool,
    locator: Option<source::Locator>,
}

impl Bound {
    /// The directory and the file must both survive. Leaf spelling
    /// disambiguates hard links; mutable metadata never belongs to the ID.
    pub(crate) fn layout_item(&self, display: &str, parsing: &OsStr) -> crate::model::LayoutItem {
        use crate::model::{LayoutItem, ObjectKey, UnresolvedLeaf};
        use std::os::windows::ffi::OsStrExt;
        fn bytes(name: &OsStr) -> Vec<u8> {
            name.encode_wide().flat_map(u16::to_le_bytes).collect()
        }
        fn append(id: &mut Vec<u8>, stamp: Stamp) {
            match stamp.id {
                Identity::File(volume, index) => {
                    id.push(1);
                    id.extend(volume.to_le_bytes());
                    id.extend(index);
                }
                Identity::Legacy(volume, hi, lo) => {
                    id.push(2);
                    id.extend(volume.to_le_bytes());
                    id.extend(hi.to_le_bytes());
                    id.extend(lo.to_le_bytes());
                }
            }
            id.extend(stamp.created.dwHighDateTime.to_le_bytes());
            id.extend(stamp.created.dwLowDateTime.to_le_bytes());
        }
        // The tagged, fixed-width parent stamp is a complete prefix of
        // the existing on-disk key, including its creation time.
        fn parent_prefix(parent: Stamp) -> Vec<u8> {
            let mut identity = b"entry:".to_vec();
            append(&mut identity, parent);
            identity
        }
        let path = Path::new(&self.source);
        let parent = self.parent.as_ref().and_then(|p| p.version);
        let key = if !path.is_absolute() && !parsing.is_empty() {
            let mut identity = b"namespace:".to_vec();
            identity.extend(bytes(parsing));
            Some(ObjectKey {
                identity,
                leaf: vec![],
            })
        } else if let (Some(parent), Some(stamp), Some(name)) =
            (parent, self.version, path.file_name())
        {
            let mut identity = parent_prefix(parent);
            append(&mut identity, stamp);
            Some(ObjectKey {
                identity,
                leaf: bytes(name),
            })
        } else {
            None
        };
        LayoutItem {
            unresolved_leaf: if key.is_none() && path.is_absolute() {
                path.file_name().map(|name| UnresolvedLeaf {
                    parent_prefix: parent.map(parent_prefix),
                    leaf: bytes(name),
                })
            } else {
                None
            },
            key,
            ..self.file_facts(display)
        }
    }

    pub(crate) fn file_facts(&self, display: &str) -> crate::model::LayoutItem {
        let path = Path::new(&self.source);
        crate::model::LayoutItem {
            key: None,
            unresolved_leaf: None,
            name: display.to_lowercase(),
            kind: match self.version {
                None => String::new(),
                Some(v) if v.is_directory() => String::from("1"),
                Some(_) => format!(
                    "2{}",
                    path.extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase()
                ),
            },
            size: self.version.filter(|v| !v.is_directory()).map(|v| v.size),
            modified: self.version.map(|v| ticks(v.written)),
        }
    }

    pub fn capture(path: &Path) -> AppResult<Self> {
        let version = stamp(path.as_os_str()).ok_or("无法确认目标身份")?;
        Ok(Self {
            source: path.into(),
            version: Some(version),
            parent: None,
            blocked: false,
            locator: None,
        })
    }

    pub fn directory(path: &Path) -> AppResult<Self> {
        use std::os::windows::fs::MetadataExt;
        let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err("拒绝不确定的目标目录".into());
        }
        Self::capture(path)
    }

    // Refuse to follow a replacement root, and deny renaming the root
    // between identity validation and subsequent relative file operations.
    pub fn lock_directory(&self) -> crate::failure::HostResult<fs::File> {
        use std::os::windows::fs::OpenOptionsExt;
        if !self.valid()
            || !Path::new(&self.source).is_absolute()
            || !self.version.is_some_and(|v| v.is_directory())
        {
            return Err("无法确认目录身份".into());
        }
        let lock = fs::File::options()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .custom_flags(
                (FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_NO_RECALL)
                    .0,
            )
            .open(&self.source)
            .map_err(|e| e.to_string())?;
        Self::directory(Path::new(&self.source))?;
        self.validate()?;
        Ok(lock)
    }

    /// Derive a child only from a trusted, still-current directory.
    /// A folder paste keeps the desktop locator *and* the target folder.
    pub fn child(&self, path: &Path) -> crate::failure::HostResult<Self> {
        if !path.is_absolute()
            || path.parent() != Some(Path::new(&self.source))
            || path.file_name().is_none()
            || !self.version.is_some_and(|v| v.is_directory())
            || self.parent.as_ref().is_some_and(|p| p.parent.is_some())
        {
            return Err("无法确认直接子项".into());
        }
        self.validate()?;
        let mut child = Self::capture(path)?;
        child.parent = Some(std::sync::Arc::new(self.clone()));
        child.validate()?;
        Ok(child)
    }

    pub fn parent_directory(&self) -> crate::failure::HostResult<Self> {
        let path = Path::new(&self.source);
        if !path.is_absolute() || self.locator.is_some() {
            return Err("没有可操作的上级目录".into());
        }
        self.validate()?;
        if let Some(parent) = &self.parent {
            return Ok((**parent).clone());
        }
        let dir = Self::directory(path.parent().ok_or("没有可操作的上级目录")?)?;
        dir.validate()?;
        self.validate()?;
        Ok(dir)
    }

    /// Batch metadata is for a view only. File commands still validate both
    /// the exact row and its parent by handle before dispatch.
    pub(crate) fn visit_children(
        &self,
        mut visit: impl FnMut(Bound, String) -> bool,
    ) -> AppResult<()> {
        use std::os::windows::fs::MetadataExt;
        let parent = std::sync::Arc::new(self.clone());
        let visibility = Visibility {
            hidden: false,
            protected: false,
            extensions: true,
        };
        let mut row = |path, version, name| {
            visit(
                Self {
                    parent: Some(parent.clone()),
                    ..Self::item(path, version)
                },
                name,
            )
        };
        if let Some(mut batch) = source::inventory::read(self) {
            batch.remove(OsStr::new("."));
            batch.remove(OsStr::new(".."));
            for (name, stamp) in batch {
                if visibility.visible(stamp.attributes)
                    && !row(
                        Path::new(&self.source).join(&name).into_os_string(),
                        Some(stamp),
                        name.to_string_lossy().into_owned(),
                    )
                {
                    break;
                }
            }
        } else {
            for entry in fs::read_dir(&self.source).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if !entry
                    .metadata()
                    .is_ok_and(|m| visibility.visible(m.file_attributes()))
                {
                    continue;
                }
                let path = entry.path().into_os_string();
                let version = stamp(&path);
                if !row(
                    path,
                    version,
                    entry.file_name().to_string_lossy().into_owned(),
                ) {
                    break;
                }
            }
        }
        Ok(())
    }

    pub fn item(source: OsString, version: Option<Stamp>) -> Self {
        Self {
            source,
            version,
            parent: None,
            blocked: false,
            locator: None,
        }
    }

    #[cfg(test)]
    pub fn with_attributes(mut self, flags: FILE_FLAGS_AND_ATTRIBUTES) -> Self {
        self.version.as_mut().unwrap().attributes |= flags.0;
        self
    }

    pub fn keeps_image_of(&self, old: &Self) -> bool {
        self.source == old.source
            && self.version == old.version
            && self.parent.as_ref().map(|p| (&p.source, p.version))
                == old.parent.as_ref().map(|p| (&p.source, p.version))
            && (self.blocked || !old.blocked)
    }

    pub fn valid(&self) -> bool {
        !self.blocked
            && self.locator.as_ref().is_none_or(|locator| {
                locator
                    .resolve()
                    .is_ok_and(|name| Path::new(&name) == Path::new(&self.source))
            })
            && self.parent.as_ref().is_none_or(|parent| {
                Path::new(&self.source).parent() == Some(Path::new(&parent.source))
                    && parent.valid()
            })
            && current(&self.source, self.version)
    }

    pub fn validate(&self) -> crate::failure::HostResult<()> {
        if self.valid() {
            Ok(())
        } else {
            Err(crate::failure::HostError::StaleItem(
                "项目已改变或不可访问，请重新选择",
            ))
        }
    }
}

pub fn current(path: &OsStr, version: Option<Stamp>) -> bool {
    !Path::new(path).is_absolute()
        || version.filter(Stamp::local).is_some_and(|before| {
            stamp(path).is_some_and(|now| {
                now.local() && (before == now || (before.is_directory() && before.same_file(&now)))
            })
        })
}

pub fn stamp(name: &OsStr) -> Option<Stamp> {
    if !Path::new(name).is_absolute() {
        return None;
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut full = FILE_ID_INFO::default();
    let has_id = unsafe {
        let handle = CreateFileW(
            &HSTRING::from(name),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL,
            None,
        )
        .ok()?;
        let result = GetFileInformationByHandle(handle, &mut info);
        let has_id = GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&raw mut full).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        result.ok()?;
        has_id
    };
    let id = if has_id && full.FileId.Identifier != [0; 16] {
        Identity::File(full.VolumeSerialNumber, full.FileId.Identifier)
    } else if info.nFileIndexHigh != 0 || info.nFileIndexLow != 0 {
        Identity::Legacy(
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        )
    } else {
        return None;
    };
    Some(Stamp {
        id,
        created: info.ftCreationTime,
        written: info.ftLastWriteTime,
        attributes: info.dwFileAttributes,
        size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
    })
}

/// Exact paths first; file IDs then follow a rename without confusing two
/// hard links, or assigning the same cell to multiple new objects.
fn mapping(
    old: &[Item],
    before: &[Option<Stamp>],
    items: &[Item],
    now: &[Option<Stamp>],
) -> Vec<Option<usize>> {
    mapping_with_retained(old, before, items, now, |_| false)
}

fn mapping_with_retained(
    old: &[Item],
    before: &[Option<Stamp>],
    items: &[Item],
    now: &[Option<Stamp>],
    retained: impl Fn(&OsStr) -> bool,
) -> Vec<Option<usize>> {
    let current = items
        .iter()
        .zip(now)
        .map(|(item, stamp)| observation(item, stamp, &retained));
    reconcile::mapping(identities(old, before), current)
}

fn identities<'a>(
    items: &'a [Item],
    stamps: &'a [Option<Stamp>],
) -> impl ExactSizeIterator<Item = (&'a OsStr, Option<reconcile::File<&'a Identity>>)> + Clone {
    items
        .iter()
        .zip(stamps)
        .map(|(item, stamp)| (item.source.as_os_str(), stamp.as_ref().map(Stamp::file_key)))
}

fn observation<'a>(
    item: &'a Item,
    stamp: &'a Option<Stamp>,
    retained: impl Fn(&OsStr) -> bool,
) -> (&'a OsStr, reconcile::Observation<&'a Identity>) {
    use reconcile::Observation;
    let observation = match stamp {
        Some(stamp) if retained(&item.source) => Observation::Retained(stamp.file_key()),
        Some(stamp) => Observation::Live(stamp.file_key()),
        None if !Path::new(&item.source).is_absolute() => Observation::Virtual,
        None if item.name == fixture::MISSING_NAME => Observation::Placeholder,
        None => Observation::Unresolved,
    };
    (&item.source, observation)
}

pub const CHANGED: u32 = WM_APP + 31;

struct DirectoryEvent(HANDLE);

impl Drop for DirectoryEvent {
    fn drop(&mut self) {
        unsafe {
            let _ = FindCloseChangeNotification(self.0);
        }
    }
}

pub(crate) struct PreparedWatch {
    shell: Vec<(shell::Pidl, SHCNRF_SOURCE)>,
    files: Vec<DirectoryEvent>,
}

// SAFETY: the owned ITEMIDLISTs are CoTaskMem buffers, not COM interfaces.
// Directory change handles are process-wide and have one owner. No HWND or
// Shell registration crosses apartments, even when a stale read is dropped.
unsafe impl Send for PreparedWatch {}

pub struct Watch {
    shell: Vec<u32>,
    files: Vec<DirectoryEvent>,
}
impl PreparedWatch {
    pub(crate) fn prepare(source: &Source) -> Self {
        let mut watch = Self {
            shell: Vec::new(),
            files: Vec::new(),
        };
        for root in source.roots() {
            if !root.valid() || source.disconnected(&root.source) {
                continue;
            }
            let path = HSTRING::from(&root.source);
            watch.directory(PCWSTR(path.as_ptr()));
            if let Ok(pidl) = shell::Pidl::new(&root.source) {
                watch
                    .shell
                    .push((pidl, SHCNRF_InterruptLevel | SHCNRF_ShellLevel));
            }
        }
        if source.layer
            && let Ok(pidl) = shell::Pidl::desktop()
        {
            watch.shell.push((pidl, SHCNRF_ShellLevel));
        }
        watch
    }

    fn directory(&mut self, path: PCWSTR) {
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_LAST_WRITE;
        match unsafe { FindFirstChangeNotificationW(path, false, flags) } {
            Ok(handle) => self.files.push(DirectoryEvent(handle)),
            Err(e) => eprintln!("operation=watch code={:?}", e.code()),
        }
    }

    pub(crate) fn attach(self, hwnd: HWND) -> Watch {
        let mut watch = Watch {
            shell: Vec::new(),
            files: self.files,
        };
        for (pidl, source) in self.shell {
            let _ = watch.subscribe(hwnd, pidl, source);
        }
        watch
    }
}

impl Watch {
    pub(crate) fn folder(root: &Bound) -> Self {
        let mut watch = PreparedWatch {
            files: Vec::new(),
            shell: Vec::new(),
        };
        let path = HSTRING::from(&root.source);
        watch.directory(PCWSTR(path.as_ptr()));
        Self {
            files: watch.files,
            shell: Vec::new(),
        }
    }

    pub(crate) fn watching(&self) -> bool {
        !self.files.is_empty()
    }

    pub fn new(hwnd: HWND, source: &Source) -> Self {
        PreparedWatch::prepare(source).attach(hwnd)
    }

    pub fn incomplete(&self, source: &Source) -> bool {
        let count = source.roots().count();
        self.files.len() != count || self.shell.len() != count + usize::from(source.layer)
    }

    fn subscribe(&mut self, hwnd: HWND, pidl: shell::Pidl, source: SHCNRF_SOURCE) -> AppResult<()> {
        let entry = SHChangeNotifyEntry {
            pidl: pidl.ptr().cast_mut(),
            fRecursive: false.into(),
        };
        let id = unsafe {
            SHChangeNotifyRegister(
                hwnd,
                source | SHCNRF_NewDelivery,
                SHCNE_DISKEVENTS.0 as i32,
                CHANGED,
                1,
                &entry,
            )
        };
        if id == 0 {
            return Err("无法监听 Shell 目录变化".into());
        }
        self.shell.push(id);
        Ok(())
    }

    // Shell notifications can coalesce or miss a second filesystem change.
    // Rearm native directory events before reading the next snapshot.
    pub fn changed(&mut self) -> bool {
        let mut changed = false;
        self.files.retain(|event| unsafe {
            let status = WaitForSingleObject(event.0, 0);
            if status == WAIT_TIMEOUT {
                return true;
            }
            changed = true;
            status == WAIT_OBJECT_0 && FindNextChangeNotification(event.0).is_ok()
        });
        changed
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        for &id in &self.shell {
            unsafe {
                let _ = SHChangeNotifyDeregister(id);
            }
        }
    }
}

pub fn acknowledge(w: WPARAM, l: LPARAM) {
    unsafe {
        let mut pidls = std::ptr::null_mut();
        let mut event = 0;
        let lock = SHChangeNotification_Lock(
            HANDLE(w.0 as _),
            l.0 as u32,
            Some(&mut pidls),
            Some(&mut event),
        );
        if !lock.is_invalid() {
            let _ = SHChangeNotification_Unlock(lock);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_rebinds_offline_rows_even_if_the_display_is_unchanged() -> AppResult<()> {
        crate::session::isolate();
        let path = fixture::fresh_dir("sync")?.join("one.txt");
        fs::write(&path, b"one").unwrap();
        let items = [Item {
            name: "one.txt".into(),
            source: path.into(),
        }];
        let offline = Source::layout_fixture(&items, Some(0))?;
        let mut online = offline.clone();
        let fresh = online.read().pop().unwrap();
        let listing = Listing::collect([fresh.clone()]);
        let transition = |source: &Source, old: &Source, rows| {
            source.transition(source.origin_changed(old), &listing, rows)
        };
        assert!(transition(&online, &online, vec![fresh.clone()]).is_none());

        let mut failed = fresh.clone();
        failed.version = None;
        failed.item.name.clear();
        failed.parsing.clear();
        let (rows, plan) = transition(&offline, &online, vec![failed]).unwrap();
        assert_eq!(plan.layout(), [Some(0)]);
        assert_eq!(plan.images(), [Some(0)]);
        let row = rows.entry(0);
        assert_eq!(row.item.name, fresh.item.name);
        assert_eq!(row.version, fresh.version);
        assert_eq!(row.parsing, fresh.parsing);
        let retained = rows.bind(&offline, 0);
        assert!(!retained.valid());
        assert!(transition(&offline, &offline, vec![]).is_none());

        let (rows, plan) = transition(&online, &offline, vec![fresh.clone()]).unwrap();
        assert_eq!(plan.layout(), [Some(0)]);
        let rebound = rows.bind(&online, 0);
        rebound.validate()?;
        assert!(!rebound.keeps_image_of(&retained));
        let mut renamed = fresh;
        renamed.parsing.push("-new");
        let (_, plan) = transition(&online, &online, vec![renamed]).unwrap();
        assert_eq!(plan.layout(), [Some(0)]);
        assert_eq!(plan.images(), [None]);
        Ok(())
    }

    #[test]
    fn continuity_uses_the_full_creation_time_but_not_mutable_metadata() {
        let item = [Item {
            name: fixture::MISSING_NAME.into(),
            source: Path::new(r"C:\fixtures").join(fixture::MISSING_NAME).into(),
        }];
        let file = Stamp {
            id: Identity::File(1, [7; 16]),
            created: FILETIME::default(),
            written: FILETIME::default(),
            attributes: FILE_ATTRIBUTE_NORMAL.0,
            size: 1,
        };
        let mut edited = file;
        edited.written.dwLowDateTime += 1;
        edited.size += 1;
        let mut reused = edited;
        reused.created.dwHighDateTime += 1;
        let remap = |before, now| mapping(&item, &[before], &item, &[now]);
        assert_eq!(remap(Some(file), Some(edited)), [Some(0)]);
        assert_eq!(remap(Some(file), Some(reused)), [None]);
        assert_eq!(remap(Some(file), None), [None]);
        assert_eq!(remap(None, Some(file)), [None]);
        assert_eq!(remap(None, None), [Some(0)]);
    }

    #[test]
    fn only_a_unique_pair_of_unmatched_links_can_follow_a_rename() {
        let version = Some(Stamp {
            id: Identity::File(42, [2; 16]),
            created: FILETIME::default(),
            written: FILETIME::default(),
            attributes: FILE_ATTRIBUTE_NORMAL.0,
            size: 2,
        });
        let rows = ["a", "b", "c"].map(|name| Item {
            name: name.into(),
            source: format!(r"C:\fixture\{name}").into(),
        });
        assert_eq!(
            mapping(&rows[..1], &[version], &rows[1..], &[version; 2]),
            [None, None]
        );
        assert_eq!(
            mapping(&rows[1..], &[version; 2], &rows[..1], &[version]),
            [None]
        );
        assert_eq!(
            mapping(&rows[..2], &[version; 2], &rows[1..], &[version; 2]),
            [Some(1), Some(0)]
        );
    }

    #[test]
    fn missing_identity_never_transfers_selection_to_replacement() {
        let file = [Item {
            name: "test.exe".into(),
            source: r"C:\fixtures\test.exe".into(),
        }];
        let first = Stamp {
            id: Identity::Legacy(1, 0, 1),
            created: FILETIME::default(),
            written: FILETIME::default(),
            attributes: FILE_ATTRIBUTE_NORMAL.0,
            size: 1,
        };
        let next = Stamp {
            id: Identity::Legacy(1, 0, 2),
            ..first
        };
        assert_eq!(mapping(&file, &[Some(first)], &file, &[None]), [None]);
        assert_eq!(mapping(&file, &[None], &file, &[Some(next)]), [None]);
        assert_eq!(mapping(&file, &[Some(first)], &file, &[Some(next)]), [None]);
        let virtual_item = [Item {
            name: "此电脑".into(),
            source: "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into(),
        }];
        assert_eq!(
            mapping(&virtual_item, &[None], &virtual_item, &[None]),
            [Some(0)]
        );
    }
}
