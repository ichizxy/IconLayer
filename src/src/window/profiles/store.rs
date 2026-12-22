//! One bounded, replace-if-unchanged file. Keep the other modes as encoded
//! records, not copies of the model; only the active mode needs decoding.
use super::*;
use crate::{
    model::codec as icons,
    shelf::{Workspace, codec as shelf},
    snapshot::Stamp,
    storage::{FixedFile, Slot},
};
use std::path::PathBuf;

const COUNT: usize = 16;
const LIMIT: usize = 8 << 20;
const MAGIC: &[u8] = b"IconLayer displays 1\n";
const INVALID: &str = "显示布局损坏或版本不兼容";
const FILE: FixedFile = FixedFile {
    slot: Slot::Displays,
    limit: LIMIT as u64,
    io: "无法读写显示布局",
    invalid: INVALID,
    conflict: "显示布局已被其他窗口修改",
};

#[derive(PartialEq)]
struct Entry {
    key: Vec<u8>,
    positions: Vec<u8>,
    shelf: Vec<u8>,
    last_id: u64,
}

impl Entry {
    fn size(&self) -> usize {
        12 + self.key.len() + self.positions.len() + self.shelf.len()
    }

    fn layout(&self) -> AppResult<(LayoutRecord, Workspace)> {
        Ok((
            icons::decode_archive(&self.positions)?,
            shelf::decode_display(&self.shelf)?,
        ))
    }
}

fn field(input: &mut &[u8]) -> AppResult<Vec<u8>> {
    let (len, rest) = input.split_first_chunk().ok_or(INVALID)?;
    let len = u32::from_le_bytes(*len) as usize;
    *input = rest;
    Ok(input.split_off(..len).ok_or(INVALID)?.to_vec())
}

fn decode(bytes: &[u8]) -> AppResult<Vec<Entry>> {
    let (body, crc) = bytes.split_last_chunk::<4>().ok_or(INVALID)?;
    if bytes.len() > LIMIT || u32::from_le_bytes(*crc) != crc32fast::hash(body) {
        return Err(INVALID.into());
    }
    let mut input = body.strip_prefix(MAGIC).ok_or(INVALID)?;
    let mut records = Vec::new();
    while !input.is_empty() {
        let key = field(&mut input)?;
        if key.is_empty() || records.len() >= COUNT || records.iter().any(|e: &Entry| e.key == key)
        {
            return Err(INVALID.into());
        }
        let mut entry = Entry {
            key,
            positions: field(&mut input)?,
            shelf: field(&mut input)?,
            last_id: 0,
        };
        // Never replace an unknown embedded version with a new projection.
        entry.last_id = entry.layout()?.1.last_id();
        records.push(entry);
    }
    Ok(records)
}

fn encode(entries: &[Entry]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    for e in entries {
        for field in [&e.key, &e.positions, &e.shelf] {
            out.extend((field.len() as u32).to_le_bytes());
            out.extend(field);
        }
    }
    out.extend(crc32fast::hash(&out).to_le_bytes());
    out
}

struct Disk {
    root: PathBuf,
    base: Option<Stamp>,
}

#[derive(Default)]
pub(super) struct Store {
    disk: Option<Disk>,
    records: Vec<Entry>,
    dirty: bool,
}

impl Store {
    pub(super) fn open(root: PathBuf) -> AppResult<Self> {
        if !(crate::session::personal()
            || cfg!(test)
                && crate::session::isolated()
                && root.parent() == Some(crate::fixture::target()?.as_path()))
        {
            return Err("显示布局仅适用于个人会话或隔离测试".into());
        }
        let (base, records) = FILE.load_stamped(&root, decode)?.unzip();
        Ok(Self {
            disk: Some(Disk { root, base }),
            records: records.unwrap_or_default(),
            dirty: false,
        })
    }

    pub(super) fn find(&self, key: &[u8]) -> Option<(LayoutRecord, Workspace)> {
        self.records.iter().find(|e| e.key == key)?.layout().ok()
    }

    pub(super) fn last_id(&self) -> u64 {
        self.records
            .iter()
            .map(|e| e.last_id)
            .max()
            .unwrap_or_default()
    }

    pub(super) fn remember(&mut self, key: &[u8], desktop: &Desktop) -> AppResult<()> {
        let next = Entry {
            key: key.to_vec(),
            positions: icons::encode(&desktop.display_positions()?, 1)?,
            shelf: shelf::encode_display(&desktop.board.workspace().display_layout())?,
            last_id: desktop.board.workspace().last_id(),
        };
        let previous = self.records.iter().position(|e| e.key == key);
        if previous.is_some_and(|i| self.records[i] == next) {
            return Ok(());
        }
        // Only a seventeenth mode can retire the oldest one. An oversized
        // capture never consumes, evicts or partially replaces a valid mode.
        let replace = previous.or_else(|| (self.records.len() == COUNT).then_some(0));
        let size = MAGIC.len() + 4 + self.records.iter().map(Entry::size).sum::<usize>()
            - replace.map_or(0, |i| self.records[i].size())
            + next.size();
        if size > LIMIT {
            return Err("显示布局过大".into());
        }
        if let Some(index) = replace {
            self.records.remove(index);
        }
        self.records.push(next);
        self.dirty = true;
        Ok(())
    }

    pub(super) fn flush(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let Some(mut disk) = self.disk.take() else {
            return;
        };
        if !cfg!(test) && !crate::session::personal() {
            return;
        }
        // Refusal leaves all in-session layouts available. Do not retry on
        // every service tick or overwrite another process's successful save.
        match FILE.replace_stamped(
            &disk.root,
            &encode(&self.records),
            disk.base,
            || Ok(()),
            || Ok(()),
        ) {
            Ok(stamp) => {
                disk.base = Some(stamp);
                self.disk = Some(disk);
            }
            Err(_) => temporary(),
        }
    }
}
