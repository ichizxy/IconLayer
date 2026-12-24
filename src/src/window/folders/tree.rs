//! One subtotal per directory, never a persistent list of files. The initial
//! walk is iterative. A journal repair walks only paths to affected branches.
use crate::snapshot::{self, Stamp};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    mem::offset_of,
    os::windows::ffi::OsStrExt,
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
use windows::{
    Win32::{Foundation::*, Storage::FileSystem::*},
    core::{HSTRING, Owned},
};

type Result<T> = std::result::Result<T, ()>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Node {
    pub id: u64,
    pub parent: u32,
    pub direct: u64,
}

#[derive(Default)]
pub(super) struct Tree {
    pub nodes: Vec<Node>,
    positions: HashMap<u64, usize>,
    pub total: u64,
    // Only recently written leaves get a delta baseline, never the full tree.
    recent: HashMap<PathBuf, u64>,
    #[cfg(test)]
    pub enumerated: usize,
}

struct Listing {
    direct: u64,
    children: Vec<(u64, OsString)>,
    sample: Option<u64>,
}

/// FileIdBothDirectoryInfo returns EOF, attributes and file references together.
/// A flat directory of small files needs no file opens or filename allocations.
fn list(path: &Path, buf: &mut [u64], sample: &[u16], live: &impl Fn() -> bool) -> Result<Listing> {
    let dir = unsafe {
        Owned::new(
            CreateFileW(
                &HSTRING::from(path.as_os_str()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
                None,
            )
            .map_err(|_| ())?,
        )
    };
    let mut out = Listing {
        direct: 0,
        children: Vec::new(),
        sample: None,
    };
    let capacity = size_of_val(buf);
    loop {
        if !live() {
            return Err(());
        }
        let read = unsafe {
            GetFileInformationByHandleEx(
                *dir,
                FileIdBothDirectoryInfo,
                buf.as_mut_ptr().cast(),
                capacity as u32,
            )
        };
        if let Err(e) = read {
            if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                return Ok(out);
            }
            return Err(());
        }
        let mut pos = 0;
        loop {
            if pos + size_of::<FILE_ID_BOTH_DIR_INFO>() > capacity || pos % 8 != 0 {
                return Err(());
            }
            // The OS writes a chain of aligned variable-length records.
            let row = unsafe { &*buf.as_ptr().byte_add(pos).cast::<FILE_ID_BOTH_DIR_INFO>() };
            if Stamp::local_attributes(row.FileAttributes) {
                let name = || -> Result<&[u16]> {
                    let offset = pos + offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
                    let len = row.FileNameLength as usize;
                    if len == 0 || len % 2 != 0 || offset + len > capacity {
                        return Err(());
                    }
                    Ok(unsafe {
                        std::slice::from_raw_parts(
                            buf.as_ptr().byte_add(offset).cast::<u16>(),
                            len / 2,
                        )
                    })
                };
                if row.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                    let name = name()?;
                    if name != [46] && name != [46, 46] {
                        out.children
                            .push((row.FileId as u64, OsString::from_wide(name)));
                    }
                } else {
                    if !sample.is_empty() && name()? == sample {
                        out.sample = Some(row.EndOfFile as u64);
                    }
                    out.direct = out
                        .direct
                        .checked_add(u64::try_from(row.EndOfFile).map_err(|_| ())?)
                        .ok_or(())?;
                }
            }
            if row.NextEntryOffset == 0 {
                break;
            }
            pos += row.NextEntryOffset as usize;
        }
    }
}

impl Tree {
    pub fn from_nodes(nodes: Vec<Node>) -> Result<Self> {
        let mut tree = Self::default();
        for (i, n) in nodes.iter().enumerate() {
            if (i == 0 && n.parent != 0)
                || (i > 0 && n.parent as usize >= i)
                || tree.positions.insert(n.id, i).is_some()
            {
                return Err(());
            }
            tree.total = tree.total.checked_add(n.direct).ok_or(())?;
        }
        if nodes.is_empty() {
            return Err(());
        }
        tree.nodes = nodes;
        Ok(tree)
    }

    fn read(
        &mut self,
        path: &Path,
        buf: &mut [u64],
        sample: &[u16],
        live: &impl Fn() -> bool,
    ) -> Result<Listing> {
        #[cfg(test)]
        {
            self.enumerated += 1;
        }
        list(path, buf, sample, live)
    }

    pub fn repair(
        &mut self,
        root: &Path,
        root_id: u64,
        changes: Option<&HashSet<u64>>,
        live: &impl Fn() -> bool,
    ) -> Result<()> {
        let reuse = changes.is_some() && self.nodes.first().is_some_and(|n| n.id == root_id);
        let mut dirty = HashSet::new();
        let mut children = HashMap::<u64, Vec<u64>>::new();
        if reuse {
            let changes = changes.unwrap();
            for n in self.nodes.iter().rev() {
                if changes.contains(&n.id) || dirty.contains(&n.id) {
                    dirty.insert(n.id);
                    dirty.insert(self.nodes[n.parent as usize].id);
                }
            }
            if dirty.is_empty() {
                return Ok(());
            }
            for n in &self.nodes[1..] {
                children
                    .entry(self.nodes[n.parent as usize].id)
                    .or_default()
                    .push(n.id);
            }
        }
        let mut next = Vec::with_capacity(self.nodes.len());
        let mut buf = vec![0u64; 8192];
        let mut paths = vec![(root_id, 0, Some(root.to_owned()))];
        while let Some((id, parent, path)) = paths.pop() {
            if !live() {
                return Err(());
            }
            let index = u32::try_from(next.len()).map_err(|_| ())?;
            let direct = if reuse
                && !dirty.contains(&id)
                && let Some(&old) = self.positions.get(&id)
            {
                for child in children.remove(&id).unwrap_or_default() {
                    paths.push((child, index, None));
                }
                self.nodes[old].direct
            } else {
                let path = path.ok_or(())?;
                let current = self.read(&path, &mut buf, &[], live)?;
                for (child, name) in current.children {
                    paths.push((child, index, Some(path.join(name))));
                }
                current.direct
            };
            next.push(Node { id, parent, direct });
        }
        let rebuilt = Self::from_nodes(next)?;
        self.recent.clear();
        self.nodes = rebuilt.nodes;
        self.positions = rebuilt.positions;
        self.total = rebuilt.total;
        Ok(())
    }

    /// Native events carry a relative path, so a write need not visit even
    /// the ancestors. A changed child-directory set needs a topology repair.
    pub fn apply(
        &mut self,
        root: &Path,
        changes: super::watch::Changes,
        live: &impl Fn() -> bool,
    ) -> Result<()> {
        let mut parents: HashMap<&Path, Vec<&Path>> = HashMap::new();
        for (file, renamed) in &changes {
            let Some(parent) = file.parent() else {
                return Err(());
            };
            // Some providers report directory timestamps along with a write.
            if !renamed
                && root
                    .join(file)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir() && Stamp::local_attributes(m.file_attributes()))
            {
                continue;
            }
            parents.entry(parent).or_default().push(file);
        }
        let mut topology = HashSet::new();
        let mut buf = vec![0u64; 8192];
        for (relative, leaves) in parents {
            let path = root.join(relative);
            let Some(key) = snapshot::stamp(path.as_os_str())
                .filter(|s| s.local() && s.is_directory())
                .and_then(Stamp::directory_key)
            else {
                topology.insert(self.nodes[0].id);
                continue;
            };
            let Some(&pos) = self.positions.get(&key[1]) else {
                continue;
            };
            let single = (leaves.len() == 1).then_some(leaves[0]);
            let renamed = leaves.iter().any(|&leaf| changes[leaf]);
            if let Some(file) = single
                && !renamed
                && let Some(previous) = self.recent.get_mut(file)
                && let Ok(m) = root.join(file).symlink_metadata()
                && m.is_file()
                && Stamp::local_attributes(m.file_attributes())
            {
                let direct = self.nodes[pos]
                    .direct
                    .checked_sub(*previous)
                    .and_then(|n| n.checked_add(m.len()))
                    .ok_or(())?;
                self.total = (self.total - self.nodes[pos].direct)
                    .checked_add(direct)
                    .ok_or(())?;
                self.nodes[pos].direct = direct;
                *previous = m.len();
                continue;
            }
            self.recent
                .retain(|name, _| name.parent() != Some(relative));
            let sample: Vec<_> = single
                .and_then(|file| file.file_name())
                .unwrap_or_default()
                .encode_wide()
                .collect();
            let current = self.read(&path, &mut buf, &sample, live)?;
            if let (Some(file), Some(n)) = (single, current.sample) {
                if self.recent.len() >= 128 {
                    self.recent.clear();
                }
                self.recent.insert(file.to_owned(), n);
            }
            let new_child = current.children.iter().any(|(id, _)| {
                !self
                    .positions
                    .get(id)
                    .is_some_and(|&i| self.nodes[i].parent as usize == pos)
            });
            let removed = renamed
                && self
                    .nodes
                    .iter()
                    .skip(1)
                    .filter(|n| n.parent as usize == pos)
                    .count()
                    != current.children.len();
            if new_child || removed {
                topology.insert(key[1]);
                continue;
            }
            let old = std::mem::replace(&mut self.nodes[pos].direct, current.direct);
            self.total = (self.total - old).checked_add(current.direct).ok_or(())?;
        }
        if !topology.is_empty() {
            self.repair(root, self.nodes[0].id, Some(&topology), live)?;
        }
        Ok(())
    }
}
