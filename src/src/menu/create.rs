//! Application-owned, exclusive creation. Never execute ShellNew commands,
//! expand user paths, or manufacture Office documents based on extension.
use crate::{AppResult, snapshot::Bound};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::{
    Win32::{Foundation::HANDLE, Storage::FileSystem::*, System::Registry::*},
    core::HSTRING,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Folder,
    Text(&'static str),
    Office(&'static str),
}
pub const TEXT: [&str; 7] = ["txt", "md", "csv", "json", "yaml", "xml", "log"];
const REGISTERED: [(&str, &str, &str, &str); 3] = [
    ("docx", "Word.Document.12", "word.docx", "Word 文档"),
    ("xlsx", "Excel.Sheet.12", "excel12.xlsx", "Excel 工作表"),
    (
        "pptx",
        "PowerPoint.Show.12",
        "powerpoint.pptx",
        "PowerPoint 演示文稿",
    ),
];

fn classes(key: &str, name: &str) -> Option<OsString> {
    let mut text = [0u16; 2048];
    let mut bytes = size_of_val(&text) as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    ok.is_ok()
        .then(|| OsString::from_wide(text.split(|&c| c == 0).next().unwrap_or_default()))
}

fn template(ext: &str) -> Option<PathBuf> {
    let (_, class, expected, _) = REGISTERED.iter().find(|v| v.0 == ext)?;
    let key = format!(r".{ext}\{class}\ShellNew");
    let value = PathBuf::from(classes(&key, "FileName")?);
    let roots = ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|p| PathBuf::from(p).join(r"Microsoft Office\Root\VFS\Windows\ShellNew"))
        .chain(std::env::var_os("SystemRoot").map(|p| PathBuf::from(p).join("ShellNew")));
    for root in roots {
        let known = root.join(expected);
        if !value.as_os_str().eq_ignore_ascii_case(known.as_os_str())
            && !value.as_os_str().eq_ignore_ascii_case(expected)
        {
            continue;
        }
        if known.ancestors().any(|dir| {
            !dir.symlink_metadata()
                .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
        }) {
            continue;
        }
        if known.is_file() {
            return Some(known);
        }
    }
    None
}

pub fn office() -> impl Iterator<Item = (Kind, &'static str)> {
    REGISTERED
        .into_iter()
        .filter_map(|(ext, _, _, label)| template(ext).map(|_| (Kind::Office(ext), label)))
}
pub fn matches_template(ext: &str, path: &Path) -> AppResult<bool> {
    Ok(
        fs::read(template(ext).ok_or("模板不可用")?).map_err(failure)?
            == fs::read(path).map_err(failure)?,
    )
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Text(ext) | Self::Office(ext) => ext,
        }
    }
    pub fn initial(self) -> &'static [u8] {
        match self {
            Self::Text("json") => b"{}\r\n",
            Self::Text("xml") => b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<root/>\r\n",
            _ => b"",
        }
    }
    fn candidate(self, n: usize) -> String {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        match self {
            Self::Folder => format!("新建文件夹{suffix}"),
            Self::Text(ext) => format!("新建文本文档{suffix}.{ext}"),
            Self::Office(ext) => format!(
                "新建{}{suffix}.{ext}",
                REGISTERED.iter().find(|o| o.0 == ext).unwrap().3
            ),
        }
    }
    fn allocate(self, path: &Path) -> io::Result<Option<File>> {
        if self == Self::Folder {
            fs::create_dir(path)?;
            Ok(None)
        } else {
            with_optional_delete(|access| new_file(path, access)).map(Some)
        }
    }
    pub fn create(self, root: &Bound) -> AppResult<Bound> {
        self.create_with(
            root,
            |p| self.allocate(p),
            |file, source| {
                if let Some(mut source) = source {
                    io::copy(&mut source, file)?;
                } else {
                    file.write_all(self.initial())?;
                }
                file.flush()
            },
        )
    }
    fn create_with(
        self,
        root: &Bound,
        mut allocate: impl FnMut(&Path) -> io::Result<Option<File>>,
        initialize: impl FnOnce(&mut File, Option<File>) -> io::Result<()>,
    ) -> AppResult<Bound> {
        let _lease = root.lock_directory()?;
        let source = if let Self::Office(ext) = self {
            let path = template(ext).ok_or("Office 模板已不可用")?;
            Some(
                File::options()
                    .read(true)
                    .share_mode(FILE_SHARE_READ.0)
                    .open(path)
                    .map_err(failure)?,
            )
        } else {
            None
        };
        // Only AlreadyExists can advance the name. Once we own a new file
        // no failure (including flush) will launch a second creation attempt.
        for n in 1..=10_000 {
            let path = Path::new(&root.source).join(self.candidate(n));
            root.validate()?;
            let file = match allocate(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(failure(e)),
            };
            if let Some(mut file) = file {
                if let Err(error) = initialize(&mut file, source) {
                    let reason = failure(error);
                    // A disposition can be pending until another reader closes.
                    if discard_partial(file).is_err()
                        || !path
                            .symlink_metadata()
                            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                    {
                        return Err(format!(
                            "{reason}；可能残留未完成的文件：{}",
                            path.display()
                        ));
                    }
                    return Err(reason);
                }
                let created = Bound::capture(&path)?;
                drop(file);
                let closed = root.child(&path)?;
                if !closed
                    .version
                    .zip(created.version)
                    .is_some_and(|(a, b)| a.same_file(&b))
                {
                    return Err("新建后目标已改变，已停止重命名".into());
                }
                return Ok(closed);
            }
            return root.child(&path);
        }
        Err("没有可用的新名称".into())
    }
}

fn new_file(path: &Path, access: FILE_ACCESS_RIGHTS) -> io::Result<File> {
    File::options()
        .write(true)
        .access_mode(access.0)
        .create_new(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
}

// A directory can allow creation but deny rollback. Only retry a denied
// request at the same name, before a file has been allocated.
fn with_optional_delete(
    mut create: impl FnMut(FILE_ACCESS_RIGHTS) -> io::Result<File>,
) -> io::Result<File> {
    match create(FILE_GENERIC_WRITE | DELETE) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => create(FILE_GENERIC_WRITE),
        result => result,
    }
}

// Never close and reopen the writer: another application could have
// committed its own bytes to the very same file in between.
fn discard_partial(file: File) -> windows::core::Result<()> {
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

fn failure(e: io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "目录或文件无写入权限".into(),
        _ => e.to_string(),
    }
}

fn valid_name(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > 255
        || name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
    {
        return false;
    }
    let base = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].into_iter().any(|s| {
        base.strip_prefix(s)
            .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
    })
}

pub fn rename(root: &Bound, item: &Bound, name: &str) -> AppResult<()> {
    let _root = root.lock_directory()?;
    if !valid_name(name) || Path::new(&item.source).parent() != Some(Path::new(&root.source)) {
        return Err("文件名无效".into());
    }
    let path = Path::new(&root.source).join(name);
    item.validate()?;
    if path == Path::new(&item.source) {
        return Ok(());
    }
    // FileRenameInfo targets the handle we validated, not a future file
    // occupying its path. ReplaceIfExists stays FALSE; never overwrite.
    use std::os::windows::ffi::OsStrExt;
    let file = File::options()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(&item.source)
        .map_err(failure)?;
    item.validate()?;
    let wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    let bytes = wide.len() * 2;
    let size = size_of::<FILE_RENAME_INFO>() + bytes;
    let mut data = vec![0usize; size.div_ceil(size_of::<usize>())];
    unsafe {
        let info = data.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        (*info).FileNameLength = bytes as u32;
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            (&raw mut (*info).FileName).cast(),
            wide.len(),
        );
        root.validate()?;
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            info.cast(),
            size as u32,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[test]
fn safe_names_and_errors() {
    for name in [
        "",
        "..",
        r"..\outside.txt",
        "a:b",
        "NUL.txt",
        "LPT1",
        "con. ",
        "out/side",
        "COM¹.txt",
    ] {
        assert!(!valid_name(name));
    }
    assert!(valid_name("工作 文档.md"));
}

#[test]
fn denied_create_does_not_try_a_second_name_or_location() -> AppResult<()> {
    // Keep ACLs untouched. Inject ERROR_ACCESS_DENIED at the actual
    // allocation boundary, after binding and locking the fixture root.
    let dir = crate::fixture::fresh_dir("menu-denied")?;
    let root = Bound::directory(&dir)?;
    for kind in [Kind::Folder, Kind::Text("json")] {
        let mut attempts = Vec::new();
        let result = kind.create_with(
            &root,
            |path| {
                attempts.push(path.to_owned());
                Err(io::Error::from_raw_os_error(5))
            },
            |_, _| unreachable!(),
        );
        assert!(result.is_err_and(|e| e.contains("权限")));
        assert_eq!(attempts, [dir.join(kind.candidate(1))]);
        assert_eq!(fs::read_dir(&dir).map_err(failure)?.count(), 0);
    }
    Ok(())
}

#[test]
fn interrupted_write_only_rolls_back_the_new_file() -> AppResult<()> {
    let dir = crate::fixture::fresh_dir("menu-partial")?;
    let root = Bound::directory(&dir)?;
    let kind = Kind::Text("json");
    let existing = dir.join(kind.candidate(1));
    let next = dir.join(kind.candidate(2));
    fs::write(&existing, b"keep").map_err(failure)?;
    let error = kind
        .create_with(
            &root,
            |p| kind.allocate(p),
            |file, _| {
                file.write_all(b"{")?;
                Err(io::Error::other("写入中断"))
            },
        )
        .unwrap_err();
    assert_eq!(error, "写入中断");
    assert_eq!(fs::read(&existing).map_err(failure)?, b"keep");
    assert!(!next.try_exists().map_err(failure)?);
    assert_eq!(fs::read_dir(&dir).map_err(failure)?.count(), 1);
    let made = kind.create(&root)?;
    assert_eq!(Path::new(&made.source), next);
    assert_eq!(fs::read(next).map_err(failure)?, kind.initial());
    Ok(())
}

#[test]
fn rollback_uses_the_original_writer_while_it_still_excludes_writes() -> AppResult<()> {
    let dir = crate::fixture::fresh_dir("menu-rollback")?;
    let root = Bound::directory(&dir)?;
    let kind = Kind::Text("json");
    let path = dir.join(kind.candidate(1));
    let mut lease = None;
    let error = kind
        .create_with(
            &root,
            |p| kind.allocate(p),
            |file, _| {
                file.write_all(b"{")?;
                // Keeping the writer alive also blocks reopening for DELETE.
                // Only the original handle can mark this file for removal.
                lease = Some(file.try_clone()?);
                assert!(File::options().write(true).open(&path).is_err());
                Err(io::Error::other("写入中断"))
            },
        )
        .unwrap_err();
    assert!(error.starts_with("写入中断"));
    drop(lease);
    assert!(!path.try_exists().map_err(failure)?);
    Ok(())
}

#[cfg(test)]
fn create_without_delete(path: &Path) -> io::Result<Option<File>> {
    let mut denied = false;
    with_optional_delete(|access| {
        if !denied {
            assert_eq!(access, FILE_GENERIC_WRITE | DELETE);
            denied = true;
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        assert_eq!(access, FILE_GENERIC_WRITE);
        new_file(path, access)
    })
    .map(Some)
}

#[test]
fn write_permission_alone_still_allows_creation() -> AppResult<()> {
    let dir = crate::fixture::fresh_dir("menu-write-only")?;
    let root = Bound::directory(&dir)?;
    let kind = Kind::Text("json");
    let item = kind.create_with(&root, create_without_delete, |file, _| {
        file.write_all(kind.initial())
    })?;
    assert_eq!(Path::new(&item.source), dir.join(kind.candidate(1)));
    assert_eq!(fs::read(&item.source).map_err(failure)?, kind.initial());
    Ok(())
}

#[test]
fn blocked_cleanup_reports_partial_file_without_retrying() -> AppResult<()> {
    let dir = crate::fixture::fresh_dir("menu-partial-held")?;
    let root = Bound::directory(&dir)?;
    let kind = Kind::Text("json");
    let path = dir.join(kind.candidate(1));
    let mut reader = None;
    let error = kind
        .create_with(&root, create_without_delete, |file, _| {
            file.write_all(b"{")?;
            reader = Some(
                File::options()
                    .read(true)
                    .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
                    .open(&path)?,
            );
            Err(io::Error::other("写入中断"))
        })
        .unwrap_err();
    drop(reader);
    assert!(error.contains("写入中断") && error.contains(&path.display().to_string()));
    assert_eq!(fs::read(&path).map_err(failure)?, b"{");
    assert_eq!(fs::read_dir(&dir).map_err(failure)?.count(), 1);
    Ok(())
}
