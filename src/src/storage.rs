//! Windows adapter for single-file desktop records. The codecs and what
//! constitutes the current version belong to each store, not to the directory.
use crate::{
    AppResult,
    snapshot::{self, Bound, Stamp},
};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};

pub(crate) mod handle;
#[cfg(test)]
mod tests;

pub(crate) enum Slot {
    Settings,
    SettingsV1,
    SettingsV2,
    Shelf,
    Displays,
    FolderSizes,
    Icons,
}

impl Slot {
    fn directory(&self, root: &Path) -> AppResult<std::path::PathBuf> {
        let folder = match self {
            Self::Settings | Self::SettingsV1 | Self::SettingsV2 => "config",
            Self::Shelf | Self::Icons | Self::Displays | Self::FolderSizes => "data",
        };
        Ok(root.join(crate::fixture::app_folder(root, folder)?))
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Settings => "settings.txt",
            Self::SettingsV1 => "settings-v1.txt",
            Self::SettingsV2 => "settings-v2.txt",
            Self::Shelf => "shelf.bin",
            Self::Displays => "displays.bin",
            Self::FolderSizes => "folder-sizes.bin",
            Self::Icons => "icons.bin",
        }
    }
}

pub(crate) struct FixedFile {
    pub slot: Slot,
    pub limit: u64,
    pub io: &'static str,
    pub invalid: &'static str,
    pub conflict: &'static str,
}

impl FixedFile {
    fn pin(&self, path: &Path) -> AppResult<File> {
        Bound::directory(path)
            .and_then(|dir| dir.lock_directory().map_err(Into::into))
            .map_err(|_| self.io.into())
    }

    fn existing<T>(
        &self,
        root: &Path,
        read: impl FnOnce(&Path) -> AppResult<Option<T>>,
    ) -> AppResult<Option<T>> {
        let _root = self.pin(root)?;
        let dir = self.slot.directory(root)?;
        match dir.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(self.io.into()),
            Ok(_) => (),
        }
        let _dir = self.pin(&dir)?;
        read(&dir.join(self.slot.name()))
    }

    fn regular(&self, meta: &fs::Metadata) -> bool {
        meta.is_file()
            && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
            && meta.len() <= self.limit
    }

    fn read(&self, path: &Path) -> AppResult<Option<Vec<u8>>> {
        let mut options = File::options();
        options
            .read(true)
            .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).0);
        // Both workspace files require an unaliased file held against changes.
        if matches!(self.slot, Slot::Shelf | Slot::Displays) {
            options.share_mode(FILE_SHARE_READ.0);
        }
        let file = match options.open(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(self.io.into()),
            Ok(file) => file,
        };
        if matches!(self.slot, Slot::Shelf | Slot::Displays) {
            crate::fixture::fixed::info(&file, false).map_err(|_| self.io)?;
        }
        let meta = file.metadata().map_err(|_| self.io)?;
        if !self.regular(&meta) {
            return Err(self.invalid.into());
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(meta.len() + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| self.io)?;
        if bytes.len() as u64 != meta.len() {
            return Err(self.conflict.into());
        }
        Ok(Some(bytes))
    }

    fn decoded<T>(
        &self,
        path: &Path,
        decode: impl FnOnce(&[u8]) -> AppResult<T>,
    ) -> AppResult<Option<T>> {
        self.read(path)?.as_deref().map(decode).transpose()
    }

    pub(crate) fn load<T>(
        &self,
        root: &Path,
        decode: impl FnOnce(&[u8]) -> AppResult<T>,
    ) -> AppResult<Option<T>> {
        self.existing(root, |path| self.decoded(path, decode))
    }

    pub(crate) fn replace<T: PartialEq>(
        &self,
        root: &Path,
        bytes: &[u8],
        expected: Option<&T>,
        decode: impl FnOnce(&[u8]) -> AppResult<T>,
    ) -> AppResult<()> {
        self.publish(
            root,
            bytes,
            |_| Ok(()),
            |path| {
                if self.decoded(path, decode)?.as_ref() != expected {
                    return Err(self.conflict.into());
                }
                Ok(())
            },
        )
    }

    fn version(&self, path: &Path) -> AppResult<Option<Stamp>> {
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Ok(m) if self.regular(&m) => snapshot::stamp(path.as_os_str())
                .filter(Stamp::local)
                .map(Some)
                .ok_or_else(|| self.io.into()),
            _ => Err(self.io.into()),
        }
    }

    pub(crate) fn load_stamped<T>(
        &self,
        root: &Path,
        decode: impl FnOnce(&[u8]) -> AppResult<T>,
    ) -> AppResult<Option<(Stamp, T)>> {
        self.existing(root, |path| {
            let Some(version) = self.version(path)? else {
                return Ok(None);
            };
            let bytes = self.read(path)?.ok_or(self.io)?;
            if self.version(path)? != Some(version) {
                return Err(self.conflict.into());
            }
            Ok(Some((version, decode(&bytes)?)))
        })
    }

    pub(crate) fn replace_stamped(
        &self,
        root: &Path,
        bytes: &[u8],
        expected: Option<Stamp>,
        before_lock: impl FnOnce() -> crate::failure::HostResult<()>,
        before_rename: impl FnOnce() -> AppResult<()>,
    ) -> crate::failure::HostResult<Stamp> {
        self.publish(
            root,
            bytes,
            |stage| {
                let next = self.version(stage)?.ok_or(self.io)?;
                before_lock()?;
                Ok(next)
            },
            |path| {
                if self.version(path)? != expected {
                    return Err(self.conflict.into());
                }
                before_rename().map_err(Into::into)
            },
        )
    }

    // Only the final compare-and-rename is serialized. The lock is per
    // record; CREATE_NEW never adopts or removes somebody else's file.
    fn writer(&self, path: &Path) -> AppResult<File> {
        File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(path.with_extension("lock"))
            .map_err(|e| match e.kind() {
                ErrorKind::AlreadyExists => self.conflict.into(),
                _ => self.io.into(),
            })
    }

    fn publish<T, E: From<String> + From<&'static str>>(
        &self,
        root: &Path,
        bytes: &[u8],
        staged: impl FnOnce(&Path) -> Result<T, E>,
        verify: impl FnOnce(&Path) -> Result<(), E>,
    ) -> Result<T, E> {
        let _root = self.pin(root)?;
        let dir = self.slot.directory(root)?;
        if let Err(e) = fs::create_dir(&dir)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(self.io.into());
        }
        let _dir = self.pin(&dir)?;
        let path = dir.join(self.slot.name());
        let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|_| self.io)?;
        let (stem, _) = self.slot.name().split_once('.').ok_or(self.io)?;
        let stage = dir.join(format!("{stem}-{guid:?}.tmp"));
        let mut file = File::create_new(&stage).map_err(|_| self.io)?;
        let result = (|| {
            file.write_all(bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| self.io)?;
            drop(file);
            let next = staged(&stage)?;
            let _writer = self.writer(&path)?;
            verify(&path)?;
            fs::rename(&stage, &path).map_err(|_| self.io)?;
            Ok(next)
        })();
        if result.is_err() {
            let _ = fs::remove_file(stage);
        }
        result
    }
}
