//! Read-only fast comparison for automatic reconciliation.
//! A directory row is a display hint, never authority for a file operation. Only
//! a complete match with a previously handle-verified stamp can be reused.
use super::*;
use std::os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle};

fn time(value: i64) -> FILETIME {
    FILETIME {
        dwLowDateTime: value as u32,
        dwHighDateTime: (value >> 32) as u32,
    }
}

// FileStatInformation (Win10 1709+) is a name lookup, not a directory
// record. It returns NumberOfLinks and the live metadata in one call.
// Win32's FileStatBasicByNameInfo is newer than our supported Windows.
// Unavailable APIs or ambiguous IDs always take the real handle path.
pub(super) fn single_unchanged(dir: &fs::File, leaf: &[u16], old: &Stamp) -> bool {
    !old.is_directory() && matches_name(dir, leaf, old)
}

fn matches_name(dir: &fs::File, leaf: &[u16], old: &Stamp) -> bool {
    use std::sync::OnceLock;
    use windows::{
        Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        core::{PWSTR, s, w},
    };

    // ntifs.h: FILE_STAT_INFORMATION, OBJECT_ATTRIBUTES, IO_STATUS_BLOCK.
    // Only the synchronous, metadata-only query is used here; no child
    // handle remains open across a rename, replacement or source outage.
    #[repr(C)]
    #[derive(Default)]
    struct Stat {
        id: i64,
        created: i64,
        accessed: i64,
        written: i64,
        changed: i64,
        allocation: i64,
        size: i64,
        attributes: u32,
        tag: u32,
        links: u32,
        access: u32,
    }
    #[repr(C)]
    struct Object {
        length: u32,
        parent: HANDLE,
        name: *mut UNICODE_STRING,
        attrs: OBJECT_ATTRIBUTE_FLAGS,
        sd: usize,
        qos: usize,
    }
    type Query =
        unsafe extern "system" fn(*const Object, *mut [usize; 2], *mut Stat, u32, u32) -> NTSTATUS;
    static QUERY: OnceLock<Option<Query>> = OnceLock::new();
    // SAFETY: ntdll is resident for the process lifetime. Resolve the
    // documented NtQueryInformationByName ABI only when it is present.
    let Some(query) = *QUERY.get_or_init(|| unsafe {
        let module = GetModuleHandleW(w!("ntdll.dll")).ok()?;
        let proc = GetProcAddress(module, s!("NtQueryInformationByName"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            Query,
        >(proc))
    }) else {
        return false;
    };
    let Identity::File(_, id) = old.id else {
        return false;
    };
    if id[8..] != [0; 8] {
        return false;
    }
    let Ok(length) = u16::try_from(leaf.len() * 2) else {
        return false;
    };
    let mut name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: PWSTR(leaf.as_ptr().cast_mut()),
    };
    let object = Object {
        length: size_of::<Object>() as u32,
        parent: HANDLE(dir.as_raw_handle()),
        name: &mut name,
        attrs: OBJ_DONT_REPARSE,
        sd: 0,
        qos: 0,
    };
    const FILE_STAT_INFORMATION: u32 = 68;
    let mut row = Stat::default();
    // SAFETY: the file lease, exact UTF-16 leaf and both outputs all
    // outlive this call; the status block occupies two pointer-sized words.
    let status = unsafe {
        query(
            &object,
            &mut [0; 2],
            &mut row,
            size_of::<Stat>() as u32,
            FILE_STAT_INFORMATION,
        )
    };
    if status != STATUS_SUCCESS
        || row.id.to_le_bytes() != id[..8]
        || time(row.created) != old.created
    {
        return false;
    }
    if old.is_directory() {
        return row.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && !deferred(row.attributes);
    }
    row.links == 1
        && time(row.written) == old.written
        && row.attributes == old.attributes
        && u64::try_from(row.size) == Ok(old.size)
}

// Anchor both lookups at the drive, not the desktop directory: a handle
// on the latter either blocks a rename or keeps resolving the moved tree.
// Ordinary DOS paths only. Ambiguous names, mount points and unsupported
// volumes fall back to opening the Shell path as before.
pub(super) struct ShellRoot {
    drive: fs::File,
    relative: HSTRING,
    version: Stamp,
    files: HashMap<OsString, Stamp>,
}

impl ShellRoot {
    pub(super) fn capture(root: &Bound) -> Option<Self> {
        use std::path::{Component, Prefix};
        let path = Path::new(&root.source);
        let Component::Prefix(prefix) = path.components().next()? else {
            return None;
        };
        if !matches!(prefix.kind(), Prefix::Disk(_)) {
            return None;
        }
        let anchor = path.ancestors().last()?;
        let relative = path.strip_prefix(anchor).ok()?;
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        {
            return None;
        }
        let version = root.version?;
        let drive = fs::File::options()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
            .custom_flags(
                (FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_NO_RECALL)
                    .0,
            )
            .open(anchor)
            .ok()?;
        let Identity::File(volume, _) = version.id else {
            return None;
        };
        let mut id = FILE_ID_INFO::default();
        unsafe {
            GetFileInformationByHandleEx(
                HANDLE(drive.as_raw_handle()),
                FileIdInfo,
                (&raw mut id).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
            .ok()?;
        }
        if id.VolumeSerialNumber != volume {
            return None;
        }
        let relative = HSTRING::from(relative.as_os_str());
        let _lease = root.lock_directory().ok()?;
        if !matches_name(&drive, &relative, &version) {
            return None;
        }
        Some(Self {
            drive,
            relative,
            version,
            files: read(root)?,
        })
    }

    pub(super) fn recheck(&self, leaf: &OsStr, old: &Stamp) -> bool {
        if self.files.get(leaf) != Some(old) {
            return false;
        }
        use std::os::windows::ffi::OsStrExt;
        let mut child = self.relative.to_vec();
        child.push(u16::from(b'\\'));
        child.extend(leaf.encode_wide());
        single_unchanged(&self.drive, &child, old)
            && matches_name(&self.drive, &self.relative, &self.version)
    }
}

pub(in crate::snapshot) fn read(root: &Bound) -> Option<HashMap<OsString, Stamp>> {
    read_keys(root, 0, |wide| OsString::from_wide(&wide))
}

// A sweep needs the exact UTF-16 leaf for both the lookup and the live
// by-name query. Keep the directory's spelling without a round trip.
pub(super) fn children_wide(root: &Bound, estimate: usize) -> Option<HashMap<Vec<u16>, Stamp>> {
    let mut files = read_keys(root, estimate + 2, std::convert::identity)?;
    files.remove(&[u16::from(b'.')][..]);
    files.remove(&[u16::from(b'.'); 2][..]);
    Some(files)
}

fn read_keys<K: Eq + std::hash::Hash>(
    root: &Bound,
    capacity: usize,
    make_key: impl Fn(Vec<u16>) -> K,
) -> Option<HashMap<K, Stamp>> {
    let Identity::File(volume, _) = root.version?.id else {
        return None;
    };
    let dir = fs::File::options()
        .access_mode(FILE_LIST_DIRECTORY.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags(
            (FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL)
                .0,
        )
        .open(&root.source)
        .ok()?;
    let mut result = HashMap::with_capacity(capacity);
    let mut words = vec![0u64; 8192];
    loop {
        let status = unsafe {
            GetFileInformationByHandleEx(
                HANDLE(dir.as_raw_handle()),
                FileIdExtdDirectoryInfo,
                words.as_mut_ptr().cast(),
                size_of_val(&words[..]) as u32,
            )
        };
        if let Err(e) = status {
            return (e.code() == ERROR_NO_MORE_FILES.to_hresult()).then_some(result);
        }
        // Each variable-length record is bounded by its next byte offset;
        // reject malformed, truncated or duplicate entries as a unit.
        let mut bytes = unsafe {
            std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), size_of_val(&words[..]))
        };
        loop {
            type Row = FILE_ID_EXTD_DIR_INFO;
            if bytes.len() < size_of::<Row>() {
                return None;
            }
            let row = unsafe { bytes.as_ptr().cast::<Row>().read_unaligned() };
            let next = row.NextEntryOffset as usize;
            let bound = if next == 0 { bytes.len() } else { next };
            let n = row.FileNameLength as usize;
            let offset = std::mem::offset_of!(Row, FileName);
            if n == 0
                || !n.is_multiple_of(2)
                || bound > bytes.len()
                || n > bound.checked_sub(offset)?
            {
                return None;
            }
            let wide: Vec<_> = bytes[offset..offset + n]
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect();
            let stamp = Stamp {
                id: Identity::File(volume, row.FileId.Identifier),
                created: time(row.CreationTime),
                written: time(row.LastWriteTime),
                size: row.EndOfFile.try_into().ok()?,
                attributes: row.FileAttributes,
            };
            if result.insert(make_key(wide), stamp).is_some() {
                return None;
            }
            if next == 0 {
                break;
            }
            bytes = &bytes[next..];
        }
    }
}

#[test]
fn bulk_recheck_matches_real_identity_and_detects_replacements() -> AppResult<()> {
    let dir = fixture::fresh_dir("inventory")?;
    let root = Bound::directory(&dir)?;
    let name = OsStr::new("图像 33.txt");
    let path = dir.join(name);
    fs::write(&path, b"same").map_err(|_| "write")?;
    let before = stamp(path.as_os_str()).ok_or("missing identity")?;
    // Unsupported volumes take the normal per-handle fallback.
    if let Some(first) = read(&root) {
        assert_eq!(first.get(name), Some(&before));
        fs::rename(&path, dir.join("previous.txt")).map_err(|_| "rename")?;
        fs::write(&path, b"same").map_err(|_| "replacement")?;
        let after = stamp(path.as_os_str()).ok_or("replacement")?;
        assert!(!before.same_file(&after));
        assert_eq!(read(&root).unwrap().get(name), Some(&after));
    }
    Ok(())
}
