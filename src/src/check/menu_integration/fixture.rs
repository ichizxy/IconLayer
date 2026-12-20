//! Files, not mock model rows. Retain the leases until the preview, drop
//! target and Shell view have all gone away. Keep screenshots out of scans.
use super::*;
use crate::{fixture::fixed, snapshot::Bound};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

pub(super) const INITIAL: usize = 7;
pub(super) const NAMES: [&str; 12] = [
    "Zulu.txt",
    "Alpha.txt",
    "Kilo.log",
    "Bravo.md",
    "Yankee.txt",
    "Charlie.txt",
    "Hotel.log",
    "R1.log",
    "R2.log",
    "R3.log",
    "R4.log",
    "R5.log",
];
const BYTES: &[u8] = b"IconLayer private menu integration\r\n";

pub(super) struct Fixture {
    pub screens: PathBuf,
    dir: Bound,
    files: Vec<Bound>,
    locks: Vec<File>,
}

fn paths() -> io::Result<(PathBuf, Vec<File>)> {
    let mut root = crate::fixture::target().map_err(io::Error::other)?;
    let mut locks = fixed::chain(&root)?;
    let stamp = std::time::UNIX_EPOCH
        .elapsed()
        .map_err(io::Error::other)?
        .as_nanos();
    let name = format!("Trial-{}-{stamp}", std::process::id());
    for part in ["menu-integration-20261213", "popup", &name] {
        root.push(part);
        match fs::create_dir(&root) {
            Ok(()) => (),
            Err(e) if part != name && e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        let next = fixed::chain(&root)?;
        fixed::require(next.len() == locks.len() + 1)?;
        locks = next;
    }
    for child in ["files", "screens"] {
        let path = root.join(child);
        fs::create_dir(&path)?;
        locks.push(
            fixed::chain(&path)?
                .pop()
                .ok_or(io::ErrorKind::InvalidData)?,
        );
    }
    println!(
        r#"{{"integration":"fixture","dir":"target/menu-integration-20261213/popup/{name}","initial":{INITIAL},"files":{NAMES:?}}}"#
    );
    Ok((root, locks))
}

impl Fixture {
    #[cfg(test)]
    pub(super) fn archive_witness(&mut self, round: usize) -> AppResult<()> {
        use windows::Win32::Storage::FileSystem::{DELETE, FILE_READ_ATTRIBUTES};
        self.check()?;
        verify!(self.files.len() == INITIAL + 1);
        let witness = self.files.pop().unwrap();
        let lease = self.locks.pop().unwrap();
        let archive = self.screens.join(format!("refresh-{round}.log"));
        // Reopen for rename, but only move the original leased identity,
        // by handle and without replacing an existing destination.
        let move_file = || -> io::Result<()> {
            let id = fixed::info(&lease, false)?;
            drop(lease);
            let file = File::options()
                .access_mode((DELETE | FILE_READ_ATTRIBUTES).0)
                .share_mode(FILE_SHARE_READ.0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(witness.source)?;
            fixed::require(fixed::info(&file, false)? == id)?;
            crate::storage::handle::Rename::exclusive(&archive).apply(&file)?;
            Ok(())
        };
        move_file().map_err(|e| format!("归档刷新见证失败：{e}"))?;
        self.check()
    }

    pub fn new() -> AppResult<Self> {
        let (root, locks) = paths().map_err(|e| format!("检查目录不可用：{e}"))?;
        let mut fixture = Self {
            screens: root.join("screens"),
            dir: Bound::directory(&root.join("files"))?,
            files: Vec::new(),
            locks,
        };
        for _ in 0..INITIAL {
            fixture.add()?;
        }
        Ok(fixture)
    }

    pub fn items(&self) -> Vec<Item> {
        self.files
            .iter()
            .zip(NAMES)
            .map(|(f, name)| Item {
                name: name.into(),
                source: f.source.clone(),
            })
            .collect()
    }

    pub fn add(&mut self) -> AppResult<()> {
        self.check()?;
        let name = NAMES.get(self.files.len()).ok_or("没有更多刷新见证文件")?;
        let path = Path::new(&self.dir.source).join(name);
        let create = || -> io::Result<File> {
            let mut writer = File::options()
                .read(true)
                .write(true)
                .create_new(true)
                .share_mode(FILE_SHARE_READ.0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(&path)?;
            let created = fixed::info(&writer, false)?;
            writer.write_all(BYTES)?;
            drop(writer);
            let lock = fixed::read_lease(&path)?;
            fixed::require(created[..3] == fixed::info(&lock, false)?[..3])?;
            Ok(lock)
        };
        self.locks
            .push(create().map_err(|e| format!("无法创建并持锁见证文件：{e}"))?);
        self.files.push(Bound::capture(&path)?);
        self.check()
    }

    pub fn check(&self) -> AppResult<()> {
        self.dir.validate()?;
        let root = Path::new(&self.dir.source);
        let names = root
            .read_dir()
            .map_err(|_| "重读目录失败")?
            .map(|e| e.map(|entry| entry.file_name()))
            .collect::<io::Result<BTreeSet<_>>>()
            .map_err(|_| "目录枚举失败")?;
        verify!(names.len() == self.files.len());
        let start = self.locks.len() - self.files.len();
        for ((bound, name), lock) in self.files.iter().zip(NAMES).zip(&self.locks[start..]) {
            bound.validate()?;
            fixed::info(lock, false).map_err(|_| "持锁文件身份异常")?;
            verify!(
                names.contains(std::ffi::OsStr::new(name))
                    && root.join(name) == Path::new(&bound.source)
            );
            verify!(fs::read(&bound.source).is_ok_and(|b| b == BYTES));
        }
        Ok(())
    }
}
