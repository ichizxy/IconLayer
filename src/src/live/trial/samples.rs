//! The supervisor creates and holds the files through the *final* check.
//! The owner may bind their names and stamps only; it never reads file data.
use super::*;
use crate::{fixture, snapshot::Bound};
use std::{
    fs::{self, File},
    io::Write,
    os::windows::{
        fs::{FileExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::*;

pub(super) const NAMES: [&str; 4] = [
    "01 项目样本.txt",
    "02 工作计划.txt",
    "03 会议记录.txt",
    "04 进度表.txt",
];
const PAYLOAD: &[u8] = b"IconLayer trial\r\n";

pub(super) fn pin_dirs(dir: &Path) -> AppResult<Vec<File>> {
    if !dir.is_absolute() {
        return Err("试验路径不可确认".into());
    }
    let mut locks = vec![];
    let mut path = PathBuf::new();
    for part in dir.components() {
        path.push(part);
        if let std::path::Component::Normal(_) = part {
            locks.push(Bound::directory(&path)?.lock_directory()?);
        }
    }
    Ok(locks)
}

pub(super) fn single_file(file: &File) -> AppResult<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(error)?;
    if info.nNumberOfLinks != 1
        || info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT).0 != 0
    {
        return Err("试验文件有链接或类型变化".into());
    }
    Ok(())
}

pub(super) fn executable() -> AppResult<Vec<File>> {
    let path = std::env::current_exe().map_err(|_| "试验程序不可用")?;
    fixture::project_target()?;
    let mut pins = pin_dirs(path.parent().ok_or("程序目录不可用")?)?;
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).0)
        .open(&path)
        .map_err(|_| "无法锁定试验程序")?;
    single_file(&file)?;
    pins.push(file);
    Ok(pins)
}

pub(super) struct Samples {
    _locks: Vec<File>,
    dir: Bound,
    files: Vec<Bound>,
    originals: Vec<File>,
}

impl Samples {
    pub(super) fn bind(nonce: &str, create: bool) -> AppResult<Self> {
        let base = if crate::session::isolated() {
            fixture::target()?
        } else {
            fixture::project_target()?
        };
        let mut locks = pin_dirs(&base)?;
        let path = base.join(format!("trial-{nonce}"));
        if create {
            fs::create_dir(&path).map_err(|_| "无法新建试验目录")?;
        }
        let dir = Bound::directory(&path)?;
        locks.push(dir.lock_directory()?);
        let mut files = Vec::new();
        let mut originals = Vec::new();
        for name in NAMES {
            let child = path.join(name);
            if create {
                let mut f = File::options()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .share_mode(FILE_SHARE_READ.0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                    .open(&child)
                    .map_err(|_| "无法独占创建试验文件")?;
                f.write_all(PAYLOAD)
                    .and_then(|_| f.sync_all())
                    .map_err(|_| "试验文件写入失败")?;
                single_file(&f)?;
                originals.push(f);
            }
            files.push(dir.child(&child)?);
        }
        let dir = Bound::directory(&path)?;
        let samples = Self {
            _locks: locks,
            dir,
            files,
            originals,
        };
        samples.verify()?;
        Ok(samples)
    }

    pub(super) fn seals(&self) -> AppResult<Vec<String>> {
        std::iter::once(&self.dir)
            .chain(&self.files)
            .enumerate()
            .map(|(i, f)| {
                let stamp = f.version.ok_or("试验对象身份缺失")?;
                Ok(format!("sample.{i}.{}", stamp.recovery_identity()))
            })
            .collect()
    }

    pub(super) fn items(&self) -> Vec<Item> {
        NAMES
            .into_iter()
            .zip(&self.files)
            .map(|(name, b)| Item {
                name: name.into(),
                source: b.source.clone(),
            })
            .collect()
    }

    pub(super) fn verify(&self) -> AppResult<()> {
        self.dir.validate()?;
        // Inventory is names only. No path lookup on a new/unknown row.
        let iter = fs::read_dir(&self.dir.source).map_err(|_| "试验目录不可用")?;
        let mut count = 0;
        for entry in iter {
            let name = entry.map_err(|_| "试验目录读取失败")?.file_name();
            if !NAMES.iter().any(|n| name == *n) {
                return Err("试验目录出现未知项目".into());
            }
            count += 1;
        }
        if count != NAMES.len() {
            return Err("试验目录项目数变化".into());
        }
        self.files.iter().try_for_each(Bound::validate)?;
        for file in &self.originals {
            single_file(file)?;
            let mut buf = [0; PAYLOAD.len() + 1];
            if !file
                .seek_read(&mut buf, 0)
                .is_ok_and(|n| n == PAYLOAD.len() && &buf[..n] == PAYLOAD)
            {
                return Err("试验文件内容变化".into());
            }
        }
        Ok(())
    }
}
