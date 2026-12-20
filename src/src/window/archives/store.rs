//! One immutable file per manual save and one replaceable rollback slot.
mod codec;
#[cfg(test)]
mod tests;

use crate::{AppResult, fixture, settings::ArchiveInfo, snapshot::Bound, storage::handle};
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::UNIX_EPOCH,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ,
    GetFileInformationByHandle,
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

fn valid(id: &str) -> bool {
    id.len() == 17
        && matches!(id.as_bytes()[16], b'b' | b'm')
        && id.as_bytes()[..16]
            .iter()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn open(path: &Path) -> AppResult<(File, codec::Index)> {
    checked(path, false)
}

fn checked(path: &Path, retire: bool) -> AppResult<(File, codec::Index)> {
    let mut file = File::options()
        .read(true)
        .access_mode(if retire {
            (FILE_GENERIC_READ | DELETE).0
        } else {
            FILE_GENERIC_READ.0
        })
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).0)
        .open(path)
        .map_err(|_| IO)?;
    let meta = file.metadata().map_err(|_| IO)?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(IO.into());
    }
    let index = codec::index(&mut file, meta.len())?;
    if !(index.info.backup && path.file_name() == Some(BACKUP.as_ref()))
        && path.file_stem() != Some(index.info.id.as_str().as_ref())
    {
        return Err(STALE.into());
    }
    if retire {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            GetFileInformationByHandle(
                windows::Win32::Foundation::HANDLE(file.as_raw_handle()),
                &mut info,
            )
        }
        .map_err(|_| IO)?;
        if info.nNumberOfLinks != 1 {
            return Err(STALE.into());
        }
        index.confirm_previous(&mut file)?;
    }
    Ok((file, index))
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
        if let Ok((_, index)) = open(&item.path()) {
            items.push(index.info);
        }
    }
    items.sort_unstable_by(|a, b| b.id.cmp(&a.id));
    Ok(items)
}

pub(super) fn load(root: &Path, id: &str) -> AppResult<Snapshot> {
    if !valid(id) {
        return Err(STALE.into());
    }
    let dir = directory(root, false)?.ok_or(STALE)?;
    let (mut file, index) = open(&dir.path.join(format!("{id}.ila"))).or_else(|error| {
        if id.ends_with('b') {
            open(&dir.path.join(BACKUP))
        } else {
            Err(error)
        }
    })?;
    if index.info.id != id {
        return Err(STALE.into());
    }
    index.read(&mut file)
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

pub(super) fn save(root: &Path, data: &Snapshot, backup: bool) -> AppResult<()> {
    write(root, data, backup)?.commit();
    Ok(())
}

/// Both the original and the new recovery point are independently readable
/// after a crash. On an incomplete rollback, just close both handles.
pub(super) struct Recovery {
    dir: Directory,
    file: File,
    prior: Option<File>,
    backup: bool,
}

impl Recovery {
    pub(super) fn discard(self) {
        let _ = handle::mark_for_deletion(&self.file);
    }

    pub(super) fn commit(self) {
        if !self.backup {
            return;
        }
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
    write(root, data, true)
}

fn write(root: &Path, data: &Snapshot, backup: bool) -> AppResult<Recovery> {
    let dir = directory(root, true)?.ok_or(IO)?;
    let previous = backup.then(|| previous(&dir)).flatten();
    let stamp = stamp()?;
    if previous
        .as_ref()
        .is_some_and(|(_, index)| index.info.id == format!("{stamp:016x}b"))
    {
        return Err(WRITE.into());
    }
    let (index, blocks) = codec::encode(data, stamp, backup)?;
    let suffix = if backup { 'b' } else { 'm' };
    let target = dir.path.join(format!("{stamp:016x}{suffix}.ila"));
    let mut file = File::options()
        .write(true)
        .access_mode((FILE_GENERIC_WRITE | DELETE).0)
        .share_mode(0)
        .create_new(true)
        .open(dir.path.join(format!("{stamp:016x}.tmp")))
        .map_err(|_| WRITE)?;
    let result = (|| -> AppResult<()> {
        file.write_all(&index).map_err(|_| WRITE)?;
        for block in blocks {
            file.write_all(block).map_err(|_| WRITE)?;
        }
        file.sync_all().map_err(|_| WRITE)?;
        handle::Rename::exclusive(&target)
            .apply(&file)
            .map_err(|_| WRITE.into())
    })();
    if result.is_err() {
        let _ = handle::mark_for_deletion(&file);
    }
    result.map(|_| Recovery {
        dir,
        file,
        prior: previous.map(|(file, _)| file),
        backup,
    })
}
