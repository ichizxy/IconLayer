//! A directory belongs to one user, surface and compatible schema family.
//! Never replace the latest valid slot. A staged file is not a commit.
use super::*;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const SLOTS: [&str; 2] = ["layout-a.bin", "layout-b.bin"];
#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
const MAGIC: &[u8; 4] = b"ILYT";
const VERSION: u8 = 2;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_ROWS: usize = 100_000;
const INVALID: &str = "布局记录损坏";
const IO: &str = "无法读写布局记录";
type Result<T> = std::result::Result<T, String>;

pub struct LayoutStore {
    dir: PathBuf,
    _lock: File,
    generation: u64,
    bytes: [Option<Slot>; 2],
    current: Option<LayoutRecord>,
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
        if metadata.file_attributes() & 0x400 != 0 {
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
        header: [u8; 5],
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
        let mut header = [0; 5];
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
        let mut store = Self {
            dir: dir.to_owned(),
            _lock: lock,
            generation: 0,
            bytes: [
                read_slot(&dir.join(SLOTS[0]))?,
                read_slot(&dir.join(SLOTS[1]))?,
            ],
            current: None,
        };
        let mut selected = None;
        let mut damaged = Vec::new();
        let mut migrate = false;
        for (index, bytes) in store.bytes.iter().enumerate() {
            let Some(slot_data) = bytes else { continue };
            let header = match slot_data {
                Slot::Data(bytes) => bytes.as_slice(),
                Slot::Oversized { header, .. } => header.as_slice(),
            };
            if header.starts_with(MAGIC) && header.get(4).is_some_and(|&v| v > VERSION) {
                return Err("布局来自更新版本，已停止写入".into());
            }
            let Slot::Data(bytes) = slot_data else {
                damaged.push(index);
                continue;
            };
            match decode(bytes) {
                Ok((generation, record)) if slot(generation) == index => {
                    if generation > store.generation {
                        selected = Some(record);
                        store.generation = generation;
                        migrate = bytes[4] < VERSION;
                    }
                }
                _ => damaged.push(index),
            }
        }
        if !migrate && damaged.is_empty() {
            store.current = selected.clone();
        }
        // Inspect BOTH slots before touching either: a future schema must
        // not be treated as damage by an older application.
        for index in damaged {
            let path = dir.join(SLOTS[index]);
            let quarantine = path.with_extension(unique("bad"));
            if quarantine.try_exists().map_err(|_| IO)? || read_slot(&path)? != store.bytes[index] {
                return Err(IO.into());
            }
            fs::rename(path, quarantine).map_err(|_| IO)?;
            store.bytes[index] = None;
        }
        Ok((store, selected))
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn save(&mut self, record: &LayoutRecord) -> Result<()> {
        if self.current.as_ref() == Some(record) {
            return Ok(());
        }
        let generation = self.generation.checked_add(1).ok_or("布局记录已满")?;
        let bytes = encode(record, generation, VERSION)?;
        self.publish(&bytes, generation)?;
        self.bytes[slot(generation)] = Some(Slot::Data(bytes));
        self.current = Some(record.clone());
        self.generation = generation;
        Ok(())
    }

    fn publish(&self, bytes: &[u8], generation: u64) -> Result<()> {
        let temporary = self.dir.join(unique(".pending"));
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|_| IO)?;
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| IO)?;
        drop(file);
        // A slot edited outside this writer is not ours to replace.
        for (name, prior) in SLOTS.iter().zip(&self.bytes) {
            if read_slot(&self.dir.join(name))? != *prior {
                return Err("布局记录已在外部改变，已停止写入".into());
            }
        }
        fs::rename(temporary, self.dir.join(SLOTS[slot(generation)])).map_err(|_| IO)?;
        Ok(())
    }
}

fn slot(generation: u64) -> usize {
    usize::from(generation.is_multiple_of(2))
}

// Length-prefixed fields are bounded independently of the enclosing file.
// v1 held aligned rows and columns at physical DPI; v2 adds free offsets,
// measured fallback DPI and view options. Both have a CRC over all fields.
fn field(bytes: &mut Vec<u8>, value: &[u8]) -> Result<()> {
    let length = u16::try_from(value.len()).map_err(|_| INVALID)?;
    bytes.extend(length.to_le_bytes());
    bytes.extend(value);
    Ok(())
}

fn encode(record: &LayoutRecord, generation: u64, version: u8) -> Result<Vec<u8>> {
    if record.rows.len() > MAX_ROWS || generation == 0 {
        return Err(INVALID.into());
    }
    let mut bytes = MAGIC.to_vec();
    bytes.push(version);
    bytes.extend(generation.to_le_bytes());
    if version == 2 {
        let view = record.view;
        bytes.push(match view.size {
            IconSize::Small => 0,
            IconSize::Medium => 1,
            IconSize::Large => 2,
        });
        bytes.push((view.visible as u8) | ((view.auto as u8) << 1) | ((view.grid as u8) << 2));
        bytes.push(match view.sort {
            None => 0,
            Some(Sort::Name) => 1,
            Some(Sort::Type) => 2,
            Some(Sort::Size) => 3,
            Some(Sort::Modified) => 4,
        });
    }
    let count = record.rows.len() as u32;
    let focus = record
        .rows
        .iter()
        .position(|(k, _)| Some(k) == record.focus.as_ref())
        .map_or(count, |i| i as u32);
    bytes.extend(count.to_le_bytes());
    bytes.extend(focus.to_le_bytes());
    let mut keys = BTreeSet::new();
    for (key, home) in &record.rows {
        if key.identity.is_empty() || !keys.insert(key) {
            return Err(INVALID.into());
        }
        field(&mut bytes, &key.identity)?;
        field(&mut bytes, &key.leaf)?;
        field(&mut bytes, home.screen.as_bytes())?;
        let r = home.work;
        for i in [r.left, r.top, r.right, r.bottom, home.col, home.row] {
            bytes.extend(i.to_le_bytes());
        }
        bytes.extend(home.physical.to_le_bytes());
        if version == 2 {
            bytes.extend(home.measured.to_le_bytes());
            bytes.extend(home.dx.to_le_bytes());
            bytes.extend(home.dy.to_le_bytes());
        }
        if bytes.len() > MAX_BYTES - 4 {
            return Err("布局记录过大".into());
        }
    }
    let checksum = crc32fast::hash(&bytes);
    bytes.extend(checksum.to_le_bytes());
    Ok(bytes)
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn read<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (value, tail) = self.0.split_first_chunk::<N>().ok_or(INVALID)?;
        self.0 = tail;
        Ok(*value)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.read::<1>()?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.read()?))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.read()?))
    }
    fn field(&mut self) -> Result<Vec<u8>> {
        let length = u16::from_le_bytes(self.read()?) as usize;
        let (data, tail) = self.0.split_at_checked(length).ok_or(INVALID)?;
        self.0 = tail;
        Ok(data.to_vec())
    }
}

fn decode(bytes: &[u8]) -> Result<(u64, LayoutRecord)> {
    let (payload, crc) = bytes.split_last_chunk::<4>().ok_or(INVALID)?;
    if crc32fast::hash(payload) != u32::from_le_bytes(*crc) {
        return Err(INVALID.into());
    }
    let mut r = Reader(payload);
    if r.read::<4>()? != *MAGIC {
        return Err(INVALID.into());
    }
    let version = r.byte()?;
    let generation = u64::from_le_bytes(r.read()?);
    if !(1..=VERSION).contains(&version) || generation == 0 {
        return Err(INVALID.into());
    }
    let mut view = View::default();
    if version == 2 {
        view.size = match r.byte()? {
            0 => IconSize::Small,
            1 => IconSize::Medium,
            2 => IconSize::Large,
            _ => return Err(INVALID.into()),
        };
        let flags = r.byte()?;
        view.visible = flags & 1 != 0;
        view.auto = flags & 2 != 0;
        view.grid = flags & 4 != 0;
        view.sort = match r.byte()? {
            0 => None,
            1 => Some(Sort::Name),
            2 => Some(Sort::Type),
            3 => Some(Sort::Size),
            4 => Some(Sort::Modified),
            _ => return Err(INVALID.into()),
        };
        if flags > 7 || view.auto && (!view.grid || view.sort.is_none()) {
            return Err(INVALID.into());
        }
    }
    let count = r.u32()? as usize;
    let focus = r.u32()? as usize;
    if count > MAX_ROWS || focus > count {
        return Err(INVALID.into());
    }
    let mut rows = Vec::new();
    let mut keys = BTreeSet::new();
    for _ in 0..count {
        let key = ObjectKey {
            identity: r.field()?,
            leaf: r.field()?,
        };
        let screen = String::from_utf8(r.field()?).map_err(|_| INVALID)?;
        let work = Rect {
            left: r.i32()?,
            top: r.i32()?,
            right: r.i32()?,
            bottom: r.i32()?,
        };
        let (col, row, physical) = (r.i32()?, r.i32()?, r.u32()?);
        let (measured, dx, dy) = if version == 2 {
            (r.u32()?, r.i32()?, r.i32()?)
        } else {
            (physical, 0, 0)
        };
        if key.identity.is_empty()
            || !keys.insert(key.clone())
            || screen.is_empty()
            || screen.starts_with("transient:")
            || !(12..=1920).contains(&physical)
            || !(12..=1920).contains(&measured)
            || work.right <= work.left
            || work.bottom <= work.top
            || !(0..work.right.saturating_sub(work.left)).contains(&col)
            || !(0..work.bottom.saturating_sub(work.top)).contains(&row)
            || dx.unsigned_abs() > 4096
            || dy.unsigned_abs() > 4096
        {
            return Err(INVALID.into());
        }
        rows.push((
            key,
            Home {
                screen,
                work,
                physical,
                measured,
                col,
                row,
                dx,
                dy,
            },
        ));
    }
    if !r.0.is_empty() {
        return Err(INVALID.into());
    }
    let focus = rows.get(focus).map(|(k, _)| k.clone());
    Ok((generation, LayoutRecord { view, rows, focus }))
}
