//! Shared sample data and handle-based identity checks for isolated fixtures.
use std::{
    fs::File,
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};

pub fn target() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("target")
}

pub const FILES: [(&str, &[u8]); 2] = [
    ("Alpha 01.txt", b"Fixture A\r\n"),
    ("Beta 02.txt", b"Fixture B\r\n"),
];

pub fn require(valid: bool) -> io::Result<()> {
    valid.then_some(()).ok_or(io::ErrorKind::InvalidData.into())
}

pub fn info(file: &File, dir: bool) -> io::Result<[u64; 4]> {
    let mut m = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut m) }?;
    require(
        m.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
            && (m.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) == dir
            && (dir || m.nNumberOfLinks == 1),
    )?;
    let t = |x: windows::Win32::Foundation::FILETIME| {
        ((x.dwHighDateTime as u64) << 32) | x.dwLowDateTime as u64
    };
    Ok([
        m.dwVolumeSerialNumber as u64,
        ((m.nFileIndexHigh as u64) << 32) | m.nFileIndexLow as u64,
        t(m.ftCreationTime),
        t(m.ftLastWriteTime),
    ])
}

pub fn chain(path: &Path) -> io::Result<Vec<File>> {
    require(path.is_absolute())?;
    let mut parts: Vec<_> = path
        .ancestors()
        .filter(|p| p.file_name().is_some())
        .collect();
    parts.reverse();
    parts
        .into_iter()
        .map(|dir| {
            let file = File::options()
                .access_mode(FILE_READ_ATTRIBUTES.0)
                .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
                .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
                .open(dir)?;
            info(&file, true)?;
            Ok(file)
        })
        .collect()
}

pub fn read_lease(path: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    info(&file, false)?;
    Ok(file)
}
