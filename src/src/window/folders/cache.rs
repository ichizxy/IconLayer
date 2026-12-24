//! Shared, disposable directory index. No paths, per-file rows or artwork.
//! Keep the newest roots within a fixed budget, independent of archive count.
use super::{
    journal::{Cursor, Journal},
    tree::{Node, Tree},
};
use crate::{
    snapshot::Stamp,
    storage::{FixedFile, Slot},
};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    time::Instant,
};

const FILE: FixedFile = FixedFile {
    slot: Slot::FolderSizes,
    limit: 8 << 20,
    io: "目录缓存不可用",
    invalid: "目录缓存无效",
    conflict: "目录缓存已更改",
};
const MAGIC: &[u8] = b"ILFC1";
type Key = [u64; 3];
struct Saved {
    key: Key,
    cursor: Cursor,
    nodes: Vec<Node>,
}
impl Saved {
    fn size(&self) -> usize {
        44 + self.nodes.len() * 20
    }
}

#[derive(Default)]
pub(super) struct Cache {
    entries: VecDeque<Saved>,
    root: Option<PathBuf>,
    version: Option<Stamp>,
    dirty: bool,
    // Nearby roots on a volume normally share the same offline interval.
    batch: HashMap<u64, (Cursor, Cursor, std::collections::HashSet<u64>, Instant)>,
}

fn take<const N: usize>(input: &mut &[u8]) -> Option<[u8; N]> {
    let (n, rest) = input.split_first_chunk()?;
    *input = rest;
    Some(*n)
}

fn decode(bytes: &[u8]) -> Option<VecDeque<Saved>> {
    let (body, checksum) = bytes.split_last_chunk::<4>()?;
    if crc32fast::hash(body) != u32::from_le_bytes(*checksum) {
        return None;
    }
    let mut input = body.strip_prefix(MAGIC)?;
    let mut entries = VecDeque::new();
    while !input.is_empty() {
        let mut number = || Some(u64::from_le_bytes(take(&mut input)?));
        let key = [number()?, number()?, number()?];
        let cursor = Cursor {
            journal: number()?,
            next: i64::from_le_bytes(take(&mut input)?),
        };
        let count = u32::from_le_bytes(take(&mut input)?) as usize;
        if count == 0 || count > input.len() / 20 {
            return None;
        }
        let mut nodes = Vec::with_capacity(count);
        for _ in 0..count {
            nodes.push(Node {
                id: u64::from_le_bytes(take(&mut input)?),
                parent: u32::from_le_bytes(take(&mut input)?),
                direct: u64::from_le_bytes(take(&mut input)?),
            });
        }
        entries.push_back(Saved { key, cursor, nodes });
    }
    Some(entries)
}

impl Cache {
    pub fn open(root: Option<PathBuf>) -> Self {
        let mut cache = Self::default();
        if let Some(path) = root {
            if let Ok(Some((stamp, entries))) =
                FILE.load_stamped(&path, |data| Ok(decode(data).unwrap_or_default()))
            {
                cache.entries = entries;
                cache.version = Some(stamp);
            }
            cache.root = Some(path);
        }
        cache
    }

    pub fn resume(
        &mut self,
        key: Key,
        journal: &Journal,
        live: &impl Fn() -> bool,
    ) -> Option<(Tree, &std::collections::HashSet<u64>)> {
        let saved = self.entries.iter().find(|s| s.key == key)?;
        if !journal.covers(saved.cursor) {
            return None;
        }
        let volume = key[0];
        if !self.batch.get(&volume).is_some_and(|(start, end, _, _)| {
            start.journal == saved.cursor.journal
                && start.next <= saved.cursor.next
                && *end == journal.end
        }) {
            let start = self
                .entries
                .iter()
                .filter(|s| {
                    s.key[0] == volume
                        && journal.covers(s.cursor)
                        && s.cursor.next.abs_diff(saved.cursor.next) < 1 << 20
                })
                .map(|s| s.cursor)
                .min_by_key(|c| c.next)
                .unwrap_or(saved.cursor);
            let dirty = journal.changes(start, live)?;
            self.batch
                .insert(volume, (start, journal.end, dirty, Instant::now()));
        }
        let tree = Tree::from_nodes(saved.nodes.clone()).ok()?;
        Some((tree, &self.batch.get(&volume)?.2))
    }

    pub fn put(&mut self, key: Key, cursor: Cursor, tree: &Tree) {
        if self.root.is_none() || tree.nodes.len() > (FILE.limit as usize - 64) / 20 {
            return;
        }
        self.entries.retain(|s| s.key != key);
        self.entries.push_front(Saved {
            key,
            cursor,
            nodes: tree.nodes.clone(),
        });
        let mut used = MAGIC.len() + 4;
        self.entries.retain(|s| {
            used += s.size();
            used <= FILE.limit as usize
        });
        self.dirty = true;
    }

    pub fn flush(&mut self) {
        self.batch
            .retain(|_, (_, _, _, at)| at.elapsed().as_secs() < 3);
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let Some(root) = &self.root else { return };
        let mut bytes = MAGIC.to_vec();
        for s in &self.entries {
            for word in s.key {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend(s.cursor.journal.to_le_bytes());
            bytes.extend(s.cursor.next.to_le_bytes());
            bytes.extend((s.nodes.len() as u32).to_le_bytes());
            for n in &s.nodes {
                bytes.extend(n.id.to_le_bytes());
                bytes.extend(n.parent.to_le_bytes());
                bytes.extend(n.direct.to_le_bytes());
            }
        }
        bytes.extend(crc32fast::hash(&bytes).to_le_bytes());
        if let Ok(version) = FILE.replace_stamped(root, &bytes, self.version, || Ok(()), || Ok(()))
        {
            self.version = Some(version);
        }
    }
}
