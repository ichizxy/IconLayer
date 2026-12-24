//! Read only non-privileged, name-free change records on the existing
//! directory handle. A cursor is useful only with complete journal coverage.
use std::{collections::HashSet, path::Path};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{IO::DeviceIoControl, Ioctl::*},
    },
    core::{HSTRING, Owned},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cursor {
    pub journal: u64,
    pub next: i64,
}

pub(super) struct Journal {
    handle: Owned<HANDLE>,
    first: i64,
    pub end: Cursor,
}

impl Journal {
    pub fn open(root: &Path) -> Option<Self> {
        unsafe {
            let handle = Owned::new(
                CreateFileW(
                    &HSTRING::from(root.as_os_str()),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS
                        | FILE_FLAG_OPEN_REPARSE_POINT
                        | FILE_FLAG_OPEN_NO_RECALL,
                    None,
                )
                .ok()?,
            );
            let mut data = USN_JOURNAL_DATA_V2::default();
            let mut returned = 0;
            DeviceIoControl(
                *handle,
                FSCTL_QUERY_USN_JOURNAL,
                None,
                0,
                Some((&raw mut data).cast()),
                size_of_val(&data) as u32,
                Some(&mut returned),
                None,
            )
            .ok()?;
            if returned < size_of::<USN_JOURNAL_DATA_V0>() as u32 || data.NextUsn < 0 {
                return None;
            }
            Some(Self {
                handle,
                first: data.FirstUsn.max(data.LowestValidUsn),
                end: Cursor {
                    journal: data.UsnJournalID,
                    next: data.NextUsn,
                },
            })
        }
    }

    pub fn covers(&self, cursor: Cursor) -> bool {
        self.end.journal == cursor.journal && (self.first..=self.end.next).contains(&cursor.next)
    }

    pub fn changes(&self, cursor: Cursor, live: &impl Fn() -> bool) -> Option<HashSet<u64>> {
        if !self.covers(cursor) {
            return None;
        }
        let mut dirty = HashSet::new();
        let mut request = READ_USN_JOURNAL_DATA_V1 {
            StartUsn: cursor.next,
            ReasonMask: u32::MAX,
            UsnJournalID: cursor.journal,
            MinMajorVersion: 2,
            MaxMajorVersion: 3,
            ..Default::default()
        };
        let mut buf = vec![0u8; 64 * 1024];
        // Bound the cost on a very busy volume after a long absence.
        let mut remaining = 32usize << 20;
        while request.StartUsn < self.end.next {
            if !live() {
                return None;
            }
            let mut returned = 0;
            unsafe {
                DeviceIoControl(
                    *self.handle,
                    FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                    Some((&raw const request).cast()),
                    size_of_val(&request) as u32,
                    Some(buf.as_mut_ptr().cast()),
                    buf.len() as u32,
                    Some(&mut returned),
                    None,
                )
                .ok()?;
            }
            remaining = remaining.checked_sub(returned as usize)?;
            let data = buf.get(..returned as usize)?;
            let (head, mut bytes) = data.split_first_chunk::<8>()?;
            let next = i64::from_le_bytes(*head);
            if next <= request.StartUsn {
                return None;
            }
            while !bytes.is_empty() {
                let len = u32::from_le_bytes(*bytes.first_chunk()?) as usize;
                let (record, tail) = bytes.split_at_checked(len)?;
                let version = u16::from_le_bytes(record.get(4..6)?.try_into().ok()?);
                let id = |start: usize| {
                    Some(u64::from_le_bytes(
                        record.get(start..start + 8)?.try_into().ok()?,
                    ))
                };
                let (file, parent) = match version {
                    2 if len >= 60 => (id(8)?, id(16)?),
                    3 if len >= 76 && id(16)? == 0 && id(32)? == 0 => (id(8)?, id(24)?),
                    _ => return None,
                };
                dirty.insert(parent);
                dirty.insert(file);
                bytes = tail;
            }
            request.StartUsn = next;
        }
        Some(dirty)
    }
}
