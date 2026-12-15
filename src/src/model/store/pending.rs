//! The staging handle is the identity of this write. Neither commit nor
//! rollback should reopen a name another process could have replaced.
use super::{IO, Result};
use std::{
    fs::File,
    io::Write,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_INFO, FILE_GENERIC_WRITE, FILE_RENAME_INFO, FileDispositionInfo,
        FileRenameInfo, SetFileInformationByHandle,
    },
};

pub(super) struct Pending {
    file: File,
    published: bool,
}

impl Pending {
    pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<Self> {
        let file = File::options()
            .write(true)
            .access_mode((FILE_GENERIC_WRITE | DELETE).0)
            .share_mode(0)
            .create_new(true)
            .open(path)
            .map_err(|_| IO)?;
        let mut staged = Self {
            file,
            published: false,
        };
        staged
            .file
            .write_all(bytes)
            .and_then(|_| staged.file.sync_all())
            .map_err(|_| IO)?;
        Ok(staged)
    }

    pub(super) fn publish(mut self, path: &Path, replace: bool) -> Result<()> {
        let name: Vec<_> = path.as_os_str().encode_wide().collect();
        let bytes = size_of_val(name.as_slice());
        let size = size_of::<FILE_RENAME_INFO>() + bytes;
        let mut data = vec![0usize; size.div_ceil(size_of::<usize>())];
        // FILE_RENAME_INFO has a trailing UTF-16 array. The word-aligned,
        // zeroed buffer includes the header and the entire destination name.
        unsafe {
            let info = data.as_mut_ptr().cast::<FILE_RENAME_INFO>();
            (*info).Anonymous.ReplaceIfExists = replace;
            (*info).FileNameLength = bytes as u32;
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                (&raw mut (*info).FileName).cast(),
                name.len(),
            );
            SetFileInformationByHandle(
                HANDLE(self.file.as_raw_handle()),
                FileRenameInfo,
                info.cast(),
                size as u32,
            )
            .map_err(|_| IO)?;
        }
        self.published = true;
        Ok(())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.published {
            let info = FILE_DISPOSITION_INFO { DeleteFile: true };
            unsafe {
                let _ = SetFileInformationByHandle(
                    HANDLE(self.file.as_raw_handle()),
                    FileDispositionInfo,
                    (&raw const info).cast(),
                    size_of_val(&info) as u32,
                );
            }
        }
    }
}
