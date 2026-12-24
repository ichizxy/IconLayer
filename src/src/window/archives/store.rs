//! Immutable manual saves, a pre-load recovery point and independent daily slots.
mod codec;
mod daily;
#[cfg(test)]
mod tests;

use crate::{
    AppResult, fixture,
    settings::{ArchiveInfo, ArchiveKind},
    snapshot::Bound,
    storage::handle,
};
pub(super) use daily::{due, save_daily};
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::UNIX_EPOCH,
};
use windows::Win32::{
    Foundation::SYSTEMTIME,
    Storage::FileSystem::{
        DELETE, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
        FILE_GENERIC_WRITE, FILE_SHARE_READ,
    },
    System::SystemInformation::GetLocalTime,
};

const BACKUP: &str = "backup.ila";
const IO: &str = "无法访问桌面存档";
const WRITE: &str = "无法写入桌面存档，原存档未更改";
const STALE: &str = "存档已变化，请刷新列表";

#[derive(Default)]
pub(super) struct Snapshot {
    pub icons: usize,
    pub custom: usize,
    pub panels: usize,
    pub layout: Vec<u8>,
    pub artwork: Vec<u8>,
    pub shelf: Vec<u8>,
    pub styles: Vec<u8>,
    pub display: Vec<u8>,
    pub loose: Vec<u8>,
    pub sizes: Vec<u8>,
}

struct Directory {
    path: PathBuf,
    _pins: Vec<File>,
}

fn directory(root: &Path, create: bool) -> AppResult<Option<Directory>> {
    let mut pins = vec![Bound::directory(root)?.lock_directory()?];
    let mut path = root.to_owned();
    for name in [fixture::app_folder(root, "data")?, "archives"] {
        path.push(name);
        match path.symlink_metadata() {
            Ok(_) => (),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                if let Err(e) = fs::create_dir(&path)
                    && e.kind() != ErrorKind::AlreadyExists
                {
                    return Err(IO.into());
                }
            }
            Err(_) => return Err(IO.into()),
        }
        pins.push(Bound::directory(&path)?.lock_directory()?);
    }
    Ok(Some(Directory { path, _pins: pins }))
}

// Pin the same directory used for saves until the Shell has accepted it.
pub(super) fn open_folder(
    root: &Path,
    open: impl FnOnce(&Bound) -> AppResult<()>,
) -> AppResult<()> {
    let dir = directory(root, true)?.ok_or(IO)?;
    open(&Bound::directory(&dir.path)?)
}

pub(super) fn now() -> SYSTEMTIME {
    unsafe { GetLocalTime() }
}

pub(super) fn day(time: SYSTEMTIME) -> AppResult<u32> {
    codec::date(time.wYear, time.wMonth, time.wDay)
}

fn id(stamp: u64, kind: ArchiveKind) -> String {
    let suffix = match kind {
        ArchiveKind::Manual => 'm',
        ArchiveKind::Recovery => 'b',
        ArchiveKind::Daily => 'd',
    };
    format!("{stamp:016x}{suffix}")
}

fn valid(id: &str) -> bool {
    id.len() == 17
        && matches!(id.as_bytes()[16], b'b' | b'm')
        && id.as_bytes()[..16]
            .iter()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

// A list selection identifies this indexed file, not just a reusable slot
// or a name somebody could recreate between confirmation and deletion.
fn token(file: &File, index: &codec::Index) -> AppResult<String> {
    let [volume, file, created, written] = fixture::fixed::info(file, false).map_err(|_| STALE)?;
    Ok(format!(
        "{}-{:08x}-{volume:x}-{file:x}-{created:x}-{written:x}",
        index.info.id, index.crc
    ))
}

fn reader(path: &Path, retire: bool) -> AppResult<Option<File>> {
    let file = File::options()
        .read(true)
        .access_mode(if retire {
            (FILE_GENERIC_READ | DELETE).0
        } else {
            FILE_GENERIC_READ.0
        })
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).0)
        .open(path);
    match file {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(IO.into()),
        Ok(file) => {
            fixture::fixed::info(&file, false).map_err(|e| match e.kind() {
                ErrorKind::InvalidData => STALE,
                _ => IO,
            })?;
            Ok(Some(file))
        }
    }
}

fn indexed(mut file: File) -> AppResult<(File, codec::Index)> {
    let size = file.metadata().map_err(|_| IO)?.len();
    let index = codec::index(&mut file, size)?;
    Ok((file, index))
}

fn open(path: &Path) -> AppResult<(File, codec::Index)> {
    checked(path, false)
}

fn checked(path: &Path, retire: bool) -> AppResult<(File, codec::Index)> {
    let (mut file, index) = indexed(reader(path, retire)?.ok_or(STALE)?)?;
    let key = &index.info.id;
    if !(index.info.kind == ArchiveKind::Recovery && path.file_name() == Some(BACKUP.as_ref()))
        && !(valid(key) && path.file_stem() == Some(key.as_str().as_ref()))
    {
        return Err(STALE.into());
    }
    if retire {
        index.confirm_previous(&mut file)?;
    }
    Ok((file, index))
}

fn summary(mut file: File, mut index: codec::Index) -> AppResult<ArchiveInfo> {
    index.info.id = token(&file, &index)?;
    index.summary(&mut file)
}

pub(super) fn list(root: &Path) -> AppResult<Vec<ArchiveInfo>> {
    let Some(dir) = directory(root, false)? else {
        return Ok(vec![]);
    };
    let mut items = Vec::new();
    for item in fs::read_dir(&dir.path).map_err(|_| IO)? {
        let item = item.map_err(|_| IO)?;
        let name = item.file_name();
        let Some(name) = name.to_str() else { continue };
        if name != BACKUP && !name.strip_suffix(".ila").is_some_and(valid) {
            continue;
        }
        if let Ok((file, index)) = open(&item.path())
            && let Ok(info) = summary(file, index)
        {
            items.push(info);
        }
    }
    items.extend(daily::list(&dir));
    items.sort_unstable_by(|a, b| b.id.cmp(&a.id));
    Ok(items)
}

fn selected(dir: &Directory, selection: &str, retire: bool) -> AppResult<(File, codec::Index)> {
    let (key, _) = selection.split_once('-').ok_or(STALE)?;
    if !valid(key) {
        return Err(STALE.into());
    }
    let check = |path: PathBuf| {
        let (file, index) = checked(&path, retire)?;
        if token(&file, &index)? != selection {
            return Err(STALE.into());
        }
        Ok((file, index))
    };
    check(dir.path.join(format!("{key}.ila"))).or_else(|error| {
        if key.ends_with('b') {
            check(dir.path.join(BACKUP))
        } else {
            Err(error)
        }
    })
}

pub(super) fn load(root: &Path, selection: &str) -> AppResult<Snapshot> {
    let dir = directory(root, false)?.ok_or(STALE)?;
    if daily::is_daily(selection) {
        return daily::load(&dir, selection);
    }
    let (mut file, index) = selected(&dir, selection, false)?;
    index.read(&mut file)
}

pub(super) fn delete(root: &Path, selection: &str) -> AppResult<()> {
    let dir = directory(root, false)?.ok_or(STALE)?;
    if daily::is_daily(selection) {
        return daily::delete(&dir, selection);
    }
    let (file, _) = selected(&dir, selection, true)?;
    handle::mark_for_deletion(&file).map_err(|_| "无法删除存档".into())
}

fn stamp() -> AppResult<u64> {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = u64::try_from(UNIX_EPOCH.elapsed().map_err(|_| IO)?.as_nanos()).map_err(|_| IO)?;
    let last = LAST
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            Some(now.max(n.saturating_add(1)))
        })
        .unwrap();
    Ok(now.max(last.saturating_add(1)))
}

pub(super) fn save(root: &Path, data: &Snapshot) -> AppResult<()> {
    let dir = directory(root, true)?.ok_or(IO)?;
    publish(&dir, data, ArchiveKind::Manual, None)?;
    Ok(())
}

/// Both the original and the new recovery point are independently readable
/// after a crash. On an incomplete rollback, just close both handles.
pub(super) struct Recovery {
    dir: Directory,
    file: File,
    prior: Option<File>,
}

impl Recovery {
    pub(super) fn discard(self) {
        let _ = handle::mark_for_deletion(&self.file);
    }

    pub(super) fn commit(self) {
        if let Some(prior) = self.prior {
            let _ = handle::mark_for_deletion(&prior);
        }
        // The ID filename is already durable and discoverable. A damaged,
        // locked or newly claimed slot must never block or be replaced.
        let _ = handle::Rename::exclusive(&self.dir.path.join(BACKUP)).apply(&self.file);
    }
}

fn previous(dir: &Directory) -> Option<(File, codec::Index)> {
    let slot = dir.path.join(BACKUP);
    if let Ok(prior) = checked(&slot, true) {
        return Some(prior);
    }
    // With a damaged slot, rotate just the latest ID-named recovery point.
    let path = fs::read_dir(&dir.path)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let id = name.to_str()?.strip_suffix(".ila")?;
            (valid(id) && id.ends_with('b')).then(|| entry.path())
        })
        .max()?;
    checked(&path, true).ok()
}

pub(super) fn prepare(root: &Path, data: &Snapshot) -> AppResult<Recovery> {
    let dir = directory(root, true)?.ok_or(IO)?;
    let previous = previous(&dir);
    let file = publish(
        &dir,
        data,
        ArchiveKind::Recovery,
        previous.as_ref().map(|(_, i)| i),
    )?;
    Ok(Recovery {
        dir,
        file,
        prior: previous.map(|(file, _)| file),
    })
}

fn publish(
    dir: &Directory,
    data: &Snapshot,
    kind: ArchiveKind,
    prior: Option<&codec::Index>,
) -> AppResult<File> {
    let stamp = stamp()?;
    let key = id(stamp, kind);
    if prior.is_some_and(|index| index.info.id == key) {
        return Err(WRITE.into());
    }
    let staged = stage(dir, data, kind, stamp, now())?;
    staged.publish(&dir.path.join(format!("{key}.ila")))
}

// Until publication the only name owned by this writer is an exclusive
// temporary file. Cleanup and publication both follow its original handle.
struct Staged(Option<File>);

impl Staged {
    fn new(
        dir: &Directory,
        stamp: u64,
        write: impl FnOnce(&mut File) -> std::io::Result<()>,
    ) -> AppResult<Self> {
        let file = File::options()
            .write(true)
            .access_mode((FILE_GENERIC_WRITE | DELETE).0)
            .share_mode(0)
            .create_new(true)
            .open(dir.path.join(format!("{stamp:016x}.tmp")))
            .map_err(|_| WRITE)?;
        let mut staged = Self(Some(file));
        let file = staged.0.as_mut().unwrap();
        write(file)
            .and_then(|_| file.sync_all())
            .map_err(|_| WRITE)?;
        Ok(staged)
    }

    fn publish(mut self, target: &Path) -> AppResult<File> {
        handle::Rename::exclusive(target)
            .apply(self.0.as_ref().unwrap())
            .map_err(|_| WRITE)?;
        Ok(self.0.take().unwrap())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(file) = &self.0 {
            let _ = handle::mark_for_deletion(file);
        }
    }
}

fn stage(
    dir: &Directory,
    data: &Snapshot,
    kind: ArchiveKind,
    stamp: u64,
    time: SYSTEMTIME,
) -> AppResult<Staged> {
    let (index, blocks) = codec::encode(data, stamp, kind, time)?;
    Staged::new(dir, stamp, |file| {
        file.write_all(&index)?;
        for block in blocks {
            file.write_all(block)?;
        }
        Ok(())
    })
}
