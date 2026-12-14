//! Reading does not create a directory or file. A confirmed edit atomically
//! publishes one snapshot, provided nobody else has changed the base version.
use super::*;
use crate::snapshot::Bound;
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ,
};

const NAME: &str = "shelf.bin";
const IO: &str = "无法读写收纳配置，未应用更改";
const CONFLICT: &str = "收纳配置已在其他窗口更改，请重新启动后再试";

pub(crate) struct Store {
    root: PathBuf,
    personal: bool,
    current: Option<Workspace>,
}

fn personal() -> bool {
    !cfg!(test) && !crate::check::isolated() && std::env::var_os("ICON_LAYER_TEST_ROOT").is_none()
}

fn pin(path: &Path) -> AppResult<File> {
    Bound::directory(path)
        .and_then(|dir| dir.lock_directory())
        .map_err(|_| IO.into())
}

fn read(path: &Path) -> AppResult<Option<Workspace>> {
    let file = match File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).0)
        .open(path)
    {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(IO.into()),
        Ok(file) => file,
    };
    // Reject directories, reparse points and hard-linked configuration files.
    crate::fixture::fixed::info(&file, false).map_err(|_| IO)?;
    let len = file.metadata().map_err(|_| IO)?.len();
    if len > codec::LIMIT as u64 {
        return Err(codec::INVALID.into());
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(len + 1).read_to_end(&mut bytes).map_err(|_| IO)?;
    if bytes.len() as u64 != len {
        return Err(CONFLICT.into());
    }
    codec::decode(&bytes).map(Some)
}

impl Store {
    /// Only the daily host may request the personal store.
    pub(crate) fn daily() -> AppResult<Self> {
        if !personal() {
            return Err("隔离会话不能访问个人收纳配置".into());
        }
        Self::open(crate::fixture::local_data()?, true)
    }

    #[cfg(test)]
    pub(crate) fn isolated(root: &Path) -> AppResult<Self> {
        if !crate::check::isolated()
            || root.file_name().is_none()
            || root.parent() != Some(crate::fixture::target()?.as_path())
        {
            return Err("需要独立的收纳测试目录".into());
        }
        Self::open(root.to_owned(), false)
    }

    fn open(root: PathBuf, personal: bool) -> AppResult<Self> {
        let _root = pin(&root)?;
        let dir = root.join("IconLayer");
        let current = match dir.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(_) => return Err(IO.into()),
            Ok(_) => {
                let _dir = pin(&dir)?;
                read(&dir.join(NAME))?
            }
        };
        Ok(Self {
            root,
            personal,
            current,
        })
    }

    /// None means first run. Some(empty) is an explicit choice to have no panels.
    pub(crate) fn record(&self) -> Option<&Workspace> {
        self.current.as_ref()
    }

    pub(crate) fn save(&mut self, next: &Workspace) -> AppResult<()> {
        if self.personal && !personal() {
            return Err(IO.into());
        }
        if self.record() == Some(next) {
            return Ok(());
        }
        let bytes = codec::encode(next)?;
        let _root = pin(&self.root)?;
        let dir = self.root.join("IconLayer");
        if let Err(e) = fs::create_dir(&dir)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(IO.into());
        }
        let _dir = pin(&dir)?;
        let path = dir.join(NAME);
        let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|_| IO)?;
        let stage = dir.join(format!("shelf-{guid:?}.tmp"));
        let mut file = File::create_new(&stage).map_err(|_| IO)?;
        let result = (|| -> AppResult<()> {
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| IO)?;
            drop(file);
            let _writer = File::options()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
                .open(dir.join("shelf.lock"))
                .map_err(|e| {
                    if e.kind() == ErrorKind::AlreadyExists {
                        CONFLICT
                    } else {
                        IO
                    }
                })?;
            if read(&path)? != self.current {
                return Err(CONFLICT.into());
            }
            fs::rename(&stage, &path).map_err(|_| IO)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(stage);
        }
        result?;
        self.current = Some(next.clone());
        Ok(())
    }
}
