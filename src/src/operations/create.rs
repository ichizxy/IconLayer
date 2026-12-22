//! Application-owned, exclusive creation. Never execute ShellNew commands,
//! expand user paths, or manufacture Office documents based on extension.
use crate::{AppResult, snapshot::Bound, storage::handle};
use file_policy::names::{created, valid_name};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
use windows::{
    Win32::{Storage::FileSystem::*, System::Registry::*},
    core::HSTRING,
};

pub use desktop_core::command::{CreateKind as Kind, TEXT_FORMATS};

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

fn candidate(kind: Kind, n: usize) -> String {
    let (label, extension) = match kind {
        Kind::Folder => ("文件夹", None),
        Kind::Text(ext) => ("文本文档", Some(ext)),
        Kind::Office(ext) => (REGISTERED.iter().find(|o| o.0 == ext).unwrap().3, Some(ext)),
    };
    created(label, extension, n)
}
fn allocate(kind: Kind, path: &Path) -> io::Result<Option<File>> {
    if kind == Kind::Folder {
        fs::create_dir(path)?;
        Ok(None)
    } else {
        with_optional_delete(|access| new_file(path, access)).map(Some)
    }
}
pub fn in_directory(kind: Kind, root: &Bound) -> crate::failure::HostResult<Bound> {
    create_with(
        kind,
        root,
        |p| allocate(kind, p),
        |file, source| {
            if let Some(mut source) = source {
                io::copy(&mut source, file)?;
            } else {
                file.write_all(kind.initial())?;
            }
            file.flush()
        },
    )
}
fn create_with(
    kind: Kind,
    root: &Bound,
    mut allocate: impl FnMut(&Path) -> io::Result<Option<File>>,
    initialize: impl FnOnce(&mut File, Option<File>) -> io::Result<()>,
) -> crate::failure::HostResult<Bound> {
    let _lease = root.lock_directory()?;
    let source = if let Kind::Office(ext) = kind {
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
        let path = Path::new(&root.source).join(candidate(kind, n));
        root.validate()?;
        let file = match allocate(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(failure(e).into()),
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
                    return Err(
                        format!("{reason}；可能残留未完成的文件：{}", path.display()).into(),
                    );
                }
                return Err(reason.into());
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
    handle::mark_for_deletion(&file)
}

fn failure(e: io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "目录或文件无写入权限".into(),
        _ => e.to_string(),
    }
}

pub fn rename(root: &Bound, item: &Bound, name: &str) -> crate::failure::HostResult<()> {
    let _root = root.lock_directory()?;
    if !valid_name(name) || Path::new(&item.source).parent() != Some(Path::new(&root.source)) {
        return Err("文件名无效".into());
    }
    let path = Path::new(&root.source).join(name);
    item.validate()?;
    if path == Path::new(&item.source) {
        return Ok(());
    }
    let file = File::options()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(&item.source)
        .map_err(failure)?;
    item.validate()?;
    let rename = handle::Rename::exclusive(&path);
    root.validate()?;
    rename.apply(&file).map_err(|e| e.to_string().into())
}

#[test]
fn renaming_to_unicode_never_replaces_an_existing_entry() -> AppResult<()> {
    let dir = crate::fixture::fresh_dir("menu-rename")?;
    let root = Bound::directory(&dir)?;
    let item = in_directory(Kind::Text("txt"), &root)?;
    let occupied = dir.join("已有.txt");
    fs::write(&occupied, b"keep").map_err(failure)?;
    assert!(rename(&root, &item, "已有.txt").is_err());
    assert_eq!(fs::read(occupied).map_err(failure)?, b"keep");
    let name = "新名字 📄.txt";
    rename(&root, &item, name)?;
    assert!(super::same(&item, &root.child(&dir.join(name))?));
    Ok(())
}

#[test]
fn numbered_names_keep_the_registered_label_and_extension() {
    assert_eq!(candidate(Kind::Folder, 2), "新建文件夹 (2)");
    assert_eq!(candidate(Kind::Text("json"), 1), "新建文本文档.json");
    assert_eq!(candidate(Kind::Office("docx"), 3), "新建Word 文档 (3).docx");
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
        let result = create_with(
            kind,
            &root,
            |path| {
                attempts.push(path.to_owned());
                Err(io::Error::from_raw_os_error(5))
            },
            |_, _| unreachable!(),
        );
        assert!(result.is_err_and(|e| e.message().contains("权限")));
        assert_eq!(attempts, [dir.join(candidate(kind, 1))]);
        assert_eq!(fs::read_dir(&dir).map_err(failure)?.count(), 0);
    }
    Ok(())
}

#[test]
fn interrupted_write_only_rolls_back_the_new_file() -> AppResult<()> {
    let dir = crate::fixture::fresh_dir("menu-partial")?;
    let root = Bound::directory(&dir)?;
    let kind = Kind::Text("json");
    let existing = dir.join(candidate(kind, 1));
    let next = dir.join(candidate(kind, 2));
    fs::write(&existing, b"keep").map_err(failure)?;
    let error = create_with(
        kind,
        &root,
        |p| allocate(kind, p),
        |file, _| {
            file.write_all(b"{")?;
            Err(io::Error::other("写入中断"))
        },
    )
    .unwrap_err();
    assert_eq!(error.message(), "写入中断");
    assert_eq!(fs::read(&existing).map_err(failure)?, b"keep");
    assert!(!next.try_exists().map_err(failure)?);
    assert_eq!(fs::read_dir(&dir).map_err(failure)?.count(), 1);
    let made = in_directory(kind, &root)?;
    assert_eq!(Path::new(&made.source), next);
    assert_eq!(fs::read(next).map_err(failure)?, kind.initial());
    Ok(())
}

#[test]
fn rollback_uses_the_original_writer_while_it_still_excludes_writes() -> AppResult<()> {
    let dir = crate::fixture::fresh_dir("menu-rollback")?;
    let root = Bound::directory(&dir)?;
    let kind = Kind::Text("json");
    let path = dir.join(candidate(kind, 1));
    let mut lease = None;
    let error = create_with(
        kind,
        &root,
        |p| allocate(kind, p),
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
    assert!(error.message().starts_with("写入中断"));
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
    let item = create_with(kind, &root, create_without_delete, |file, _| {
        file.write_all(kind.initial())
    })?;
    assert_eq!(Path::new(&item.source), dir.join(candidate(kind, 1)));
    assert_eq!(fs::read(&item.source).map_err(failure)?, kind.initial());
    Ok(())
}

#[test]
fn blocked_cleanup_reports_partial_file_without_retrying() -> AppResult<()> {
    let dir = crate::fixture::fresh_dir("menu-partial-held")?;
    let root = Bound::directory(&dir)?;
    let kind = Kind::Text("json");
    let path = dir.join(candidate(kind, 1));
    let mut reader = None;
    let error = create_with(kind, &root, create_without_delete, |file, _| {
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
    assert!(
        error.message().contains("写入中断")
            && error.message().contains(&path.display().to_string())
    );
    assert_eq!(fs::read(&path).map_err(failure)?, b"{");
    assert_eq!(fs::read_dir(&dir).map_err(failure)?.count(), 1);
    Ok(())
}
