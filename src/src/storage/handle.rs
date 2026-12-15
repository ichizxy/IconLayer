//! Effects on a file already held by the caller. Never resolve its source
//! name again, or fall back to copy/delete when a rename crosses volumes.
use std::{
    fs::File,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::Path,
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            FILE_DISPOSITION_INFO, FILE_RENAME_INFO, FileDispositionInfo, FileRenameInfo,
            SetFileInformationByHandle,
        },
    },
    core::Result,
};

// Prepare the variable-length request before the caller's final validation.
pub(crate) struct Rename {
    data: Vec<usize>,
    size: u32,
}

impl Rename {
    pub(crate) fn exclusive(path: &Path) -> Self {
        Self::prepare(path, false)
    }

    fn prepare(path: &Path, replace: bool) -> Self {
        let name: Vec<_> = path.as_os_str().encode_wide().collect();
        let bytes = size_of_val(name.as_slice());
        let size = size_of::<FILE_RENAME_INFO>() + bytes;
        // Word alignment covers the HANDLE. The zeroed header leaves
        // RootDirectory null; FileNameLength counts bytes, not UTF-16 units.
        let mut data = vec![0usize; size.div_ceil(size_of::<usize>())];
        unsafe {
            let info = data.as_mut_ptr().cast::<FILE_RENAME_INFO>();
            (*info).Anonymous.ReplaceIfExists = replace;
            (*info).FileNameLength = bytes as u32;
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                (&raw mut (*info).FileName).cast(),
                name.len(),
            );
        }
        Self {
            data,
            size: size as u32,
        }
    }

    pub(crate) fn apply(self, file: &File) -> Result<()> {
        unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileRenameInfo,
                self.data.as_ptr().cast(),
                self.size,
            )
        }
    }
}

// Only the layout journal may replace a slot it has already compared.
pub(crate) fn publish_layout(file: &File, slot: &Path, replace: bool) -> Result<()> {
    Rename::prepare(slot, replace).apply(file)
}

pub(crate) fn mark_for_deletion(file: &File) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    }
}

#[test]
fn disposition_follows_the_exclusive_handle_not_its_previous_name() {
    use std::{fs, os::windows::fs::OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{DELETE, FILE_GENERIC_WRITE};

    let dir = crate::fixture::fresh_dir("handle-identity").unwrap();
    let from = dir.join("original");
    let to = dir.join("移动 📁.txt");
    let writer = File::options()
        .write(true)
        .access_mode((FILE_GENERIC_WRITE | DELETE).0)
        .share_mode(0)
        .create_new(true)
        .open(&from)
        .unwrap();
    Rename::exclusive(&to).apply(&writer).unwrap();
    assert!(to.is_file() && !from.exists());
    fs::write(&from, b"other writer").unwrap();
    mark_for_deletion(&writer).unwrap();
    drop(writer);
    assert!(!to.try_exists().unwrap());
    assert_eq!(fs::read(from).unwrap(), b"other writer");
}
