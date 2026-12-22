//! Inspect only fixed daily names. Never scan manual saves on a timer.
use super::*;
use crate::settings::DAILY_SLOTS;
use std::io::Read;
use windows::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;

fn lock(dir: &Directory) -> AppResult<File> {
    File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
        .open(dir.path.join("daily.lock"))
        .map_err(|_| "每日存档正在使用，请稍后重试".into())
}

struct Slot {
    path: PathBuf,
}

struct Archive {
    file: File,
    index: codec::Index,
    prior: bool,
}

impl Slot {
    fn new(dir: &Directory, number: usize) -> Self {
        Self {
            path: dir.path.join(format!("daily-{number}.ila")),
        }
    }

    // Between the two exclusive renames an interruption leaves exactly the
    // old snapshot at .prior. The same read path serves listing and loading.
    fn open(&self, retire: bool) -> AppResult<Option<Archive>> {
        let (file, prior) = match reader(&self.path, retire)? {
            Some(file) => (file, false),
            None => {
                let Some(file) = reader(&self.path.with_extension("prior"), retire)? else {
                    return Ok(None);
                };
                (file, true)
            }
        };
        let (file, index) = indexed(file)?;
        if index.info.kind != ArchiveKind::Daily {
            return Err(STALE.into());
        }
        Ok(Some(Archive { file, index, prior }))
    }

    // Only a complete, newer primary can supersede a valid old daily
    // archive. A crash after publication may have left both names behind.
    fn confirm(&self, current: &mut Archive) -> AppResult<()> {
        current.index.confirm_previous(&mut current.file)?;
        if !current.prior
            && let Some(old) = reader(&self.path.with_extension("prior"), true)?
        {
            let (mut old, index) = indexed(old)?;
            if index.info.kind != ArchiveKind::Daily
                || index.day >= current.index.day
                || index.info.id >= current.index.info.id
            {
                return Err(STALE.into());
            }
            index.confirm_previous(&mut old)?;
            handle::mark_for_deletion(&old).map_err(|_| IO)?;
        }
        Ok(())
    }

    // A deletion leaves just a local date, never a name or payload. Write
    // this before deleting; otherwise a restart could regenerate today's save.
    fn marker(&self, retire: bool) -> AppResult<Option<(File, u32)>> {
        let Some(mut file) = reader(&self.path.with_extension("day"), retire)? else {
            return Ok(None);
        };
        let mut bytes = [0u8; 12];
        file.read_exact(&mut bytes).map_err(codec::read_error)?;
        if file.metadata().map_err(|_| IO)?.len() != 12
            || &bytes[..4] != b"ILD1"
            || crc32fast::hash(&bytes[..8]).to_le_bytes() != bytes[8..]
        {
            return Err(STALE.into());
        }
        let n = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let date = codec::date(
            (n / 10_000).try_into().map_err(|_| STALE)?,
            ((n / 100) % 100) as u16,
            (n % 100) as u16,
        )?;
        Ok(Some((file, date)))
    }
}

pub(super) fn is_daily(selection: &str) -> bool {
    selection.as_bytes().get(16..18) == Some(b"d-")
}

pub(super) fn list(dir: &Directory) -> impl Iterator<Item = ArchiveInfo> {
    (1..=DAILY_SLOTS).filter_map(|number| {
        let entry = Slot::new(dir, number).open(false).ok()??;
        summary(entry.file, entry.index).ok()
    })
}

fn selected(dir: &Directory, selection: &str, retire: bool) -> AppResult<(Slot, Archive)> {
    for number in 1..=DAILY_SLOTS {
        let slot = Slot::new(dir, number);
        if let Ok(Some(entry)) = slot.open(retire)
            && token(&entry.file, &entry.index)? == selection
        {
            return Ok((slot, entry));
        }
    }
    Err(STALE.into())
}

pub(super) fn load(dir: &Directory, selection: &str) -> AppResult<Snapshot> {
    let (_, mut entry) = selected(dir, selection, false)?;
    entry.index.read(&mut entry.file)
}

pub(super) fn delete(dir: &Directory, selection: &str) -> AppResult<()> {
    let _lock = lock(dir)?;
    let (slot, mut entry) = selected(dir, selection, true)?;
    slot.confirm(&mut entry)?;
    let Archive { file, index, .. } = entry;
    let already_marked = match slot.marker(true)? {
        Some((marker, day)) if day < index.day => {
            // The last reuse committed its archive but did not reach marker cleanup.
            handle::mark_for_deletion(&marker).map_err(|_| IO)?;
            false
        }
        Some((_, day)) if day == index.day => true,
        Some(_) => return Err(STALE.into()),
        None => false,
    };
    let marker = if already_marked {
        None
    } else {
        let mut bytes = b"ILD1".to_vec();
        bytes.extend(index.day.to_le_bytes());
        bytes.extend(crc32fast::hash(&bytes).to_le_bytes());
        Some(
            Staged::new(dir, stamp()?, |f| f.write_all(&bytes))?
                .publish(&slot.path.with_extension("day"))?,
        )
    };
    if handle::mark_for_deletion(&file).is_err() {
        if let Some(marker) = marker {
            let _ = handle::mark_for_deletion(&marker);
        }
        return Err("无法删除存档".into());
    }
    Ok(())
}

#[derive(PartialEq)]
struct Candidate {
    number: usize,
    date: u32,
    previous: Option<String>,
    marker: Option<u32>,
}

#[derive(PartialEq)]
pub(in crate::window::archives) struct Plan(Vec<Candidate>);

fn choose(dir: &Directory, today: u32) -> AppResult<Option<Plan>> {
    let mut candidates = Vec::new();
    for number in 1..=DAILY_SLOTS {
        let slot = Slot::new(dir, number);
        // An unreadable slot might hold today's archive. Defer the entire
        // decision for a sharing violation, but isolate malformed records.
        let entry = slot.open(false);
        let marker = slot.marker(false);
        if entry.as_ref().is_err_and(|e| e == IO) || marker.as_ref().is_err_and(|e| e == IO) {
            return Err(IO.into());
        }
        if entry
            .as_ref()
            .is_ok_and(|v| v.as_ref().is_some_and(|e| e.index.day == today))
            || marker
                .as_ref()
                .is_ok_and(|v| v.as_ref().is_some_and(|(_, day)| *day == today))
        {
            return Ok(None);
        }
        let (Ok(entry), Ok(marker)) = (entry, marker) else {
            continue;
        };
        let (date, previous) = match entry {
            Some(e) => (e.index.day, Some(token(&e.file, &e.index)?)),
            None => (0, None),
        };
        candidates.push(Candidate {
            number,
            date,
            previous,
            marker: marker.map(|(_, d)| d),
        });
    }
    if candidates.is_empty() {
        return Err(WRITE.into());
    }
    candidates.sort_by_key(|slot| slot.date);
    Ok(Some(Plan(candidates)))
}

pub(in crate::window::archives) fn due(root: &Path, today: u32) -> AppResult<Option<Plan>> {
    let dir = directory(root, true)?.ok_or(IO)?;
    let _lock = lock(&dir)?;
    choose(&dir, today)
}

pub(in crate::window::archives) fn save_daily(
    root: &Path,
    data: &Snapshot,
    time: SYSTEMTIME,
    plan: Plan,
) -> AppResult<()> {
    let dir = directory(root, true)?.ok_or(IO)?;
    let stamp = stamp()?;
    let staged = stage(&dir, data, ArchiveKind::Daily, stamp, time)?;
    let _lock = lock(&dir)?;
    let Some(current) = choose(&dir, day(time)?)? else {
        return Ok(());
    };
    if plan != current {
        return Err(STALE.into());
    }
    for candidate in plan.0 {
        let slot = Slot::new(&dir, candidate.number);
        let marker = slot.marker(true)?;
        if marker.as_ref().map(|(_, day)| *day) != candidate.marker {
            return Err(STALE.into());
        }
        let mut prior = None;
        if let Some(selection) = candidate.previous {
            let mut entry = slot.open(true)?.ok_or(STALE)?;
            if token(&entry.file, &entry.index)? != selection
                || entry.index.info.id == id(stamp, ArchiveKind::Daily)
            {
                return Err(STALE.into());
            }
            if slot.confirm(&mut entry).is_err() {
                // Corrupt payloads and foreign side files stay untouched.
                continue;
            }
            // Never resolve an old name again for deletion, or blind-replace
            // whatever now occupies it. Only a verified, pinned file may move.
            if !entry.prior {
                handle::Rename::exclusive(&slot.path.with_extension("prior"))
                    .apply(&entry.file)
                    .map_err(|_| WRITE)?;
            }
            prior = Some(entry.file);
        }
        publish(staged, &slot, prior)?;
        if let Some((marker, _)) = marker {
            let _ = handle::mark_for_deletion(&marker);
        }
        return Ok(());
    }
    Err(WRITE.into())
}

fn publish(staged: Staged, slot: &Slot, prior: Option<File>) -> AppResult<()> {
    let published = match staged.publish(&slot.path) {
        Ok(file) => file,
        Err(error) => {
            if let Some(prior) = prior {
                let _ = handle::Rename::exclusive(&slot.path).apply(&prior);
            }
            return Err(error);
        }
    };
    if let Some(prior) = prior
        && handle::mark_for_deletion(&prior).is_err()
    {
        if handle::mark_for_deletion(&published).is_ok() {
            drop(published);
            let _ = handle::Rename::exclusive(&slot.path).apply(&prior);
        }
        return Err(WRITE.into());
    }
    Ok(())
}
