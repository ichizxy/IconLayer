//! Outgoing drag only. This authenticates the selected directory entry, never
//! relaxes the policy used for layout, artwork, or deletion paths.
use std::{
    fs::OpenOptions,
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetFileInformationByHandle, MAXIMUM_REPARSE_DATA_BUFFER_SIZE,
    },
    System::{IO::DeviceIoControl, Ioctl::FSCTL_GET_REPARSE_POINT},
};

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct EntryWitness {
    key: organizer::ItemId,
    reparse: Option<Vec<u8>>,
}

impl EntryWitness {
    /// Presentation-only identity; it does not authorize a file operation.
    pub(crate) fn key(&self) -> &organizer::ItemId {
        &self.key
    }

    pub(crate) fn into_key(self) -> organizer::ItemId {
        self.key
    }

    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)?;
        let handle = HANDLE(file.as_raw_handle());
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            GetFileInformationByHandle(handle, &mut info).map_err(io::Error::other)?;
        }
        if info.nFileIndexHigh == 0 && info.nFileIndexLow == 0 {
            return Err(io::Error::other("no persistent file index"));
        }
        let reparse = if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            // File index is not enough when the same entry is retargeted in
            // place. Record its reparse data without opening the target.
            let mut data = vec![0u8; MAXIMUM_REPARSE_DATA_BUFFER_SIZE as usize];
            let mut length = 0u32;
            unsafe {
                DeviceIoControl(
                    handle,
                    FSCTL_GET_REPARSE_POINT,
                    None,
                    0,
                    Some(data.as_mut_ptr().cast()),
                    data.len() as u32,
                    Some(&mut length),
                    None,
                )
                .map_err(io::Error::other)?;
            }
            if !(8..=MAXIMUM_REPARSE_DATA_BUFFER_SIZE).contains(&length) {
                return Err(io::Error::other("incomplete reparse data"));
            }
            data.truncate(length as usize);
            Some(data)
        } else {
            None
        };
        Ok(Self {
            key: crate::host::file_information_key(&info),
            reparse,
        })
    }
}

pub(crate) enum PressWitness {
    Catalogue(organizer::ItemId),
    Entry(EntryWitness),
}

impl PressWitness {
    pub(crate) fn matches(&self, current: &EntryWitness) -> bool {
        match self {
            Self::Catalogue(key) => current.reparse.is_none() && current.key == *key,
            Self::Entry(entry) => entry == current,
        }
    }
}
