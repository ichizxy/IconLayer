//! One outstanding recursive read per root. The worker owns all handles and
//! buffers, including cancellation. No callbacks outlive the allocation.
use std::{
    collections::BTreeMap,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{
            IO::*,
            Threading::{CreateEventW, WaitForSingleObject},
        },
    },
    core::{HSTRING, Owned, PCWSTR},
};

pub(super) type Changes = BTreeMap<PathBuf, bool>;

/// A name change invalidates a directory even if a replacement is already
/// present. Ordinary writes only invalidate the reported leaf.
fn parse(words: &[u32], bytes: usize) -> Option<Changes> {
    let mut changes = Changes::new();
    let mut pos = 0;
    loop {
        let [next, action, len] = *words.get(pos / 4..)?.first_chunk::<3>()?;
        if !(1..=5).contains(&action) || len == 0 || len % 2 != 0 {
            return None;
        }
        let end = pos + 12 + len as usize;
        if end > bytes {
            return None;
        }
        let name = words.get(pos / 4 + 3..end.div_ceil(4))?;
        let utf16: Vec<_> = name
            .iter()
            .flat_map(|x| [*x as u16, (x >> 16) as u16])
            .take(len as usize / 2)
            .collect();
        if utf16.contains(&0) {
            return None;
        }
        let path = PathBuf::from(OsString::from_wide(&utf16));
        if !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return None;
        }
        *changes.entry(path).or_default() |= action != FILE_ACTION_MODIFIED.0;
        if next == 0 {
            return Some(changes);
        }
        if next % 4 != 0 || pos + (next as usize) < end {
            return None;
        }
        pos += next as usize;
    }
}

pub(super) struct Watch {
    dir: Owned<HANDLE>,
    event: Owned<HANDLE>,
    io: Box<OVERLAPPED>,
    buf: Box<[u32; 4096]>,
    pending: bool,
}

impl Watch {
    pub(super) fn new(root: &Path) -> Option<Self> {
        let dir = unsafe {
            Owned::new(
                CreateFileW(
                    &HSTRING::from(root.as_os_str()),
                    FILE_LIST_DIRECTORY.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS
                        | FILE_FLAG_OPEN_REPARSE_POINT
                        | FILE_FLAG_OPEN_NO_RECALL
                        | FILE_FLAG_OVERLAPPED,
                    None,
                )
                .ok()?,
            )
        };
        let event = unsafe { Owned::new(CreateEventW(None, true, false, PCWSTR::null()).ok()?) };
        let mut watch = Self {
            dir,
            event,
            io: Box::default(),
            buf: Box::new([0; 4096]),
            pending: false,
        };
        watch.arm().then_some(watch)
    }

    fn arm(&mut self) -> bool {
        *self.io = OVERLAPPED {
            hEvent: *self.event,
            ..Default::default()
        };
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_ATTRIBUTES;
        self.pending = unsafe {
            ReadDirectoryChangesW(
                *self.dir,
                self.buf.as_mut_ptr().cast(),
                size_of_val(&*self.buf) as u32,
                true,
                flags,
                None,
                Some(&mut *self.io),
                None,
            )
        }
        .is_ok();
        self.pending
    }

    /// None = idle. A failed read or buffer overflow invalidates just this root.
    pub(super) fn poll(&mut self) -> Option<Result<Changes, ()>> {
        match unsafe { WaitForSingleObject(*self.event, 0) } {
            WAIT_TIMEOUT => return None,
            WAIT_OBJECT_0 => {}
            _ => return Some(Err(())),
        }
        let mut bytes = 0;
        let result = unsafe { GetOverlappedResult(*self.dir, &*self.io, &mut bytes, true) };
        self.pending = false;
        if result.is_err() || bytes == 0 {
            return Some(Err(()));
        }
        let batch = parse(&*self.buf, bytes as usize);
        Some(if self.arm() { batch.ok_or(()) } else { Err(()) })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if self.pending {
            unsafe {
                let _ = CancelIoEx(*self.dir, Some(&*self.io));
                let mut bytes = 0;
                let _ = GetOverlappedResult(*self.dir, &*self.io, &mut bytes, true);
            }
        }
    }
}
