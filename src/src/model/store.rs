//! A directory belongs to one user, surface and compatible schema family.
//! Never replace the latest valid slot. A staged file is not a commit.
use super::{
    LayoutRecord,
    codec::{HEADER_LEN, MAX_BYTES},
    recovery::{self, Journal, SLOT_COUNT},
};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "store/pending.rs"]
mod pending;
const SLOTS: [&str; SLOT_COUNT] = ["layout-a.bin", "layout-b.bin"];
#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
const IO: &str = "无法读写布局记录";
type Result<T> = std::result::Result<T, String>;

pub struct LayoutStore {
    dir: PathBuf,
    _lock: File,
    journal: Journal,
    bytes: [Option<Slot>; SLOT_COUNT],
}

fn plain(path: &Path, directory: bool) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(IO.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(IO.into());
        }
    }
    if (directory && metadata.is_dir()) || (!directory && metadata.is_file()) {
        Ok(true)
    } else {
        Err(IO.into())
    }
}

#[derive(PartialEq)]
enum Slot {
    Data(Vec<u8>),
    Oversized {
        header: [u8; HEADER_LEN],
        length: u64,
        modified: SystemTime,
    },
}

fn read_slot(path: &Path) -> Result<Option<Slot>> {
    if !plain(path, false)? {
        return Ok(None);
    }
    let mut file = File::open(path).map_err(|_| IO)?;
    let metadata = file.metadata().map_err(|_| IO)?;
    if metadata.len() > MAX_BYTES as u64 {
        // Read only the format and version. Apply the same future-version
        // guard to large and small slots before quarantining either one.
        let mut header = [0; HEADER_LEN];
        file.read_exact(&mut header).map_err(|_| IO)?;
        return Ok(Some(Slot::Oversized {
            header,
            length: metadata.len(),
            modified: metadata.modified().map_err(|_| IO)?,
        }));
    }
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| IO)?;
    if bytes.len() as u64 != metadata.len() {
        return Err("读取时布局记录长度已改变".into());
    }
    Ok(Some(Slot::Data(bytes)))
}

fn unique(prefix: &str) -> String {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{prefix}-{}-{now}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )
}

impl LayoutStore {
    pub fn open(dir: &Path) -> Result<(Self, Option<LayoutRecord>)> {
        if !dir.is_absolute() || !plain(dir, true)? {
            return Err("布局目录不可用".into());
        }
        let lock = dir.join("layout.lock");
        plain(&lock, false)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)
            .map_err(|_| IO)?;
        lock.try_lock().map_err(|_| "布局记录正在使用")?;
        let mut bytes = [
            read_slot(&dir.join(SLOTS[0]))?,
            read_slot(&dir.join(SLOTS[1]))?,
        ];
        let recovery = recovery::recover(bytes.each_ref().map(|slot| match slot {
            None => recovery::Slot::Missing,
            Some(Slot::Data(data)) => recovery::Slot::Data(data),
            Some(Slot::Oversized { header, .. }) => recovery::Slot::Oversized(header),
        }))?;
        for (index, damaged) in recovery.damaged.into_iter().enumerate() {
            if !damaged {
                continue;
            }
            let path = dir.join(SLOTS[index]);
            let quarantine = path.with_extension(unique("bad"));
            if quarantine.try_exists().map_err(|_| IO)? || read_slot(&path)? != bytes[index] {
                return Err(IO.into());
            }
            fs::rename(path, quarantine).map_err(|_| IO)?;
            bytes[index] = None;
        }
        let store = Self {
            dir: dir.to_owned(),
            _lock: lock,
            journal: recovery.journal,
            bytes,
        };
        Ok((store, recovery.selected))
    }

    pub fn generation(&self) -> u64 {
        self.journal.generation()
    }

    pub fn save(&mut self, record: &LayoutRecord) -> Result<()> {
        let Some(write) = self.journal.prepare(record)? else {
            return Ok(());
        };
        let index = write.slot();
        let result = publish(&self.dir, &self.bytes, index, write.bytes());
        self.bytes[index] = Some(Slot::Data(write.finish(result)?));
        Ok(())
    }
}

fn publish(
    dir: &Path,
    slots: &[Option<Slot>; SLOT_COUNT],
    index: usize,
    bytes: &[u8],
) -> Result<()> {
    let staged = pending::Pending::write(&dir.join(unique(".pending")), bytes)?;
    // A slot edited outside this writer is not ours to replace.
    for (name, prior) in SLOTS.iter().zip(slots) {
        if read_slot(&dir.join(name))? != *prior {
            return Err("布局记录已在外部改变，已停止写入".into());
        }
    }
    staged.publish(&dir.join(SLOTS[index]), slots[index].is_some())
}
