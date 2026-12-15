//! The staging handle is the identity of this write. Neither commit nor
//! rollback should reopen a name another process could have replaced.
use super::{IO, Result};
use crate::storage::handle;
use std::{fs::File, io::Write, os::windows::fs::OpenOptionsExt, path::Path};
use windows::Win32::Storage::FileSystem::{DELETE, FILE_GENERIC_WRITE};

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
        handle::publish_layout(&self.file, path, replace).map_err(|_| IO)?;
        self.published = true;
        Ok(())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.published {
            let _ = handle::mark_for_deletion(&self.file);
        }
    }
}
