use super::paste::{Commit, Progress};
use super::*;
use crate::{shell, storage::handle};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File},
    io::Write,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::PathBuf,
};
use windows::{
    Win32::{Foundation::HANDLE, Storage::FileSystem::*, System::Com::*, UI::Shell::*},
    core::{HSTRING, Interface},
};

// An in-root child can otherwise be redirected through a replacement of an
// intermediate ancestor, even when the final directory itself is pinned.
pub(super) fn guard_directory(dir: &Bound) -> crate::failure::HostResult<Vec<File>> {
    let path = Path::new(&dir.source);
    if !local_path(path) {
        return Err("拒绝不明确的目录".into());
    }
    let parents = path
        .ancestors()
        .skip(1)
        .filter(|p| p.parent().is_some())
        .collect::<Vec<_>>();
    let mut locks = Vec::new();
    for p in parents.into_iter().rev() {
        locks.push(Bound::directory(p)?.lock_directory()?);
    }
    locks.push(dir.lock_directory()?);
    Ok(locks)
}

pub(super) fn volume(item: &Bound) -> HostResult<u64> {
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags(
            (FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
                .0,
        )
        .open(&item.source)
        .map_err(|_| "无法检查源和目标卷")?;
    let mut info = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
        .map_err(|_| "无法检查源和目标卷")?;
    }
    item.validate()?;
    Ok(info.VolumeSerialNumber)
}

pub(super) fn pin(src: &Bound, modify: bool) -> AppResult<File> {
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0 | if modify { DELETE.0 } else { 0 })
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(
            (FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
                .0,
        )
        .open(&src.source)
        .map_err(|_| "源被占用或无权操作")?;
    src.validate()?;
    Ok(file)
}

pub(super) fn move_entry(
    src: &Bound,
    dir: &Bound,
    path: &Path,
    check: Validate<'_>,
) -> AppResult<ResultItem> {
    Ok(move_bound(src, dir, path, check)?.status())
}

pub(super) fn move_bound(
    src: &Bound,
    dir: &Bound,
    path: &Path,
    check: Validate<'_>,
) -> AppResult<Commit> {
    // An atomic rename by handle cannot replace an existing destination.
    // It also refuses cross-volume copy+delete, which has no such guarantee.
    let file = pin(src, true)?;
    rename_locked(&file, path, &|| {
        check()?;
        dir.validate()?;
        src.validate().map_err(String::from)
    })?;
    drop(file);
    Ok(match dir.child(path) {
        Ok(dst) if vacant(Path::new(&src.source)) && same(src, &dst) => Commit::Done(dst),
        _ => Commit::Uncertain("无法核对新位置".into()),
    })
}

pub(super) fn rename_locked(file: &File, path: &Path, check: Validate<'_>) -> AppResult<()> {
    let rename = handle::Rename::exclusive(path);
    check()?;
    rename.apply(file).map_err(shell::error)
}

#[test]
fn a_pinned_move_honors_revocation_and_a_last_moment_collision() -> AppResult<()> {
    let root = crate::fixture::fresh_dir("move-check")?;
    let source = root.join("source");
    let path = root.join("目标 📄.txt");
    fs::write(&source, b"original").unwrap();
    let src = Bound::capture(&source)?;
    let dir = Bound::directory(&root)?;
    let denied = move_bound(&src, &dir, &path, &|| {
        assert!(File::options().access_mode(DELETE.0).open(&source).is_err());
        Err("cancelled".into())
    });
    assert_eq!(denied.err().as_deref(), Some("cancelled"));
    assert!(src.valid() && vacant(&path));
    let collision = move_bound(&src, &dir, &path, &|| {
        File::create_new(&path)
            .unwrap()
            .write_all(b"other")
            .unwrap();
        Ok(())
    });
    assert!(collision.is_err());
    assert_eq!(fs::read(source).unwrap(), b"original");
    assert_eq!(fs::read(path).unwrap(), b"other");
    Ok(())
}

fn shortcut(src: &Bound) -> AppResult<Vec<u8>> {
    unsafe {
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(shell::error)?;
        link.SetPath(&HSTRING::from(&src.source))
            .map_err(shell::error)?;
        let stream = SHCreateMemStream(None).ok_or("无法创建快捷方式")?;
        let persist: IPersistStream = link.cast().map_err(shell::error)?;
        persist.Save(&stream, true).map_err(shell::error)?;
        let mut end = 0;
        stream
            .Seek(0, STREAM_SEEK_END, Some(&mut end))
            .map_err(shell::error)?;
        if end == 0 || end > 8 * 1024 * 1024 {
            return Err("无效的快捷方式".into());
        }
        stream
            .Seek(0, STREAM_SEEK_SET, None)
            .map_err(shell::error)?;
        let mut bytes = vec![0u8; end as usize];
        let mut read = 0;
        stream
            .Read(bytes.as_mut_ptr().cast(), end as u32, Some(&mut read))
            .ok()
            .map_err(shell::error)?;
        if read != end as u32 {
            return Err("快捷方式写入不完整".into());
        }
        Ok(bytes)
    }
}

pub(super) fn read_link(path: &Path) -> AppResult<PathBuf> {
    unsafe {
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(shell::error)?;
        let persist: IPersistFile = link.cast().map_err(shell::error)?;
        persist
            .Load(&HSTRING::from(path.as_os_str()), STGM_READ)
            .map_err(shell::error)?;
        let mut bytes = vec![0u16; 32768];
        link.GetPath(&mut bytes, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .map_err(shell::error)?;
        let n = bytes.iter().position(|s| *s == 0).ok_or("无效的快捷方式")?;
        Ok(PathBuf::from(OsString::from_wide(&bytes[..n])))
    }
}

fn io_error(_: std::io::Error) -> String {
    "目录不可访问".into()
}

#[derive(Default)]
struct Inventory {
    // Pin existing entries before Shell ever sees the source tree.
    locks: Vec<File>,
    entries: BTreeMap<PathBuf, (bool, u64)>,
    folders: Vec<Bound>,
}

impl Inventory {
    fn read(path: &Path, progress: &Progress) -> AppResult<Self> {
        let mut out = Self::default();
        let mut next = vec![path.to_owned()];
        while let Some(item) = next.pop() {
            progress.tick("正在检查文件夹", path, out.locks.len() as u64, 0)?;
            let bound = Bound::capture(&item)?;
            if !local(&bound) {
                return Err("目录含无法安全复制的项目".into());
            }
            let file = pin(&bound, false)?;
            let meta = file.metadata().map_err(io_error)?;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err("目录含重解析点".into());
            }
            if meta.is_dir() {
                out.folders.push(bound);
                for child in fs::read_dir(&item).map_err(io_error)? {
                    progress.tick(
                        "正在检查文件夹",
                        path,
                        (out.locks.len() + next.len()) as u64,
                        0,
                    )?;
                    next.push(child.map_err(io_error)?.path());
                }
            }
            out.entries.insert(
                item.strip_prefix(path).unwrap().to_owned(),
                (meta.is_dir(), meta.len()),
            );
            out.locks.push(file);
        }
        Ok(out)
    }

    fn current(&self, progress: &Progress) -> AppResult<bool> {
        for (index, d) in self.folders.iter().enumerate() {
            progress.tick(
                "正在核对目录",
                Path::new(&d.source),
                index as u64,
                self.folders.len() as u64,
            )?;
            if snapshot::stamp(&d.source) != d.version {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub(super) fn shell_item(item: &Bound) -> AppResult<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(&item.source), None).map_err(shell::error) }
}

pub(super) enum Performed {
    Finished,
    Aborted,
    Unconfirmed,
}
pub(super) fn perform(
    op: &IFileOperation,
    _sink: &IFileOperationProgressSink,
) -> AppResult<Performed> {
    unsafe {
        let result = op.PerformOperations();
        Ok(match op.GetAnyOperationsAborted() {
            Ok(aborted) if aborted.as_bool() => Performed::Aborted,
            Ok(_) if result.is_ok() => Performed::Finished,
            _ => Performed::Unconfirmed,
        })
    }
}

pub(super) fn copy_folder(
    src: &Bound,
    dir: &Bound,
    path: &Path,
    progress: &Progress,
    run: impl FnOnce(&IFileOperation, &IFileOperationProgressSink) -> AppResult<Performed>,
) -> AppResult<Commit> {
    let before = Inventory::read(Path::new(&src.source), progress)?;
    let receipt = receipt::Receipt::default();
    let sink = receipt.sink(Path::new(&src.source), Path::new(&dir.source));
    unsafe {
        let op: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).map_err(shell::error)?;
        let dialog = if let Some(hwnd) = progress.owner {
            op.SetOwnerWindow(hwnd).map_err(shell::error)?;
            FILEOPERATION_FLAGS(0)
        } else {
            FOF_SILENT
        };
        op.SetOperationFlags(
            dialog
                | FOF_NOERRORUI
                | FOF_NOCONFIRMMKDIR
                | FOFX_NOCOPYHOOKS
                | FOFX_EARLYFAILURE
                | FOF_NO_CONNECTED_ELEMENTS
                | FOF_NORECURSEREPARSE
                | FOF_RENAMEONCOLLISION,
        )
        .map_err(shell::error)?;
        op.CopyItem(
            &shell_item(src)?,
            &shell_item(dir)?,
            &HSTRING::from(path.file_name().ok_or("无效目标")?),
            &sink,
        )
        .map_err(shell::error)?;
        progress.check()?;
        if !vacant(path) || !before.current(progress)? {
            return Err("目标已存在或目录已变化".into());
        }
        progress.pause(); // The Shell owns progress and Cancel while copying.
        progress.check()?;
        src.validate()?;
        dir.validate()?;
        match run(&op, &sink) {
            Ok(Performed::Finished) => {}
            Ok(Performed::Aborted) => return Ok(Commit::Aborted),
            _ => return Ok(Commit::Uncertain("未收到文件夹复制回执".into())),
        }
    }
    // Never credit a competing entry at the originally requested name.
    if let Some(created) = receipt.take()
        && dir.valid()
        && src.valid()
        && created.current()
        && before.current(progress).unwrap_or(false)
        && let Ok(dst) = dir.child(&created.path)
        && !same(src, &dst)
        && Inventory::read(&created.path, progress)
            .is_ok_and(|after| after.entries == before.entries)
        && created.current()
    {
        return Ok(if created.path == path {
            Commit::Done(dst)
        } else {
            Commit::Renamed(dst)
        });
    }
    Ok(if progress.stopped() {
        Commit::Aborted
    } else {
        Commit::Uncertain("未能核对文件夹副本".into())
    })
}

pub(super) fn link(
    src: &Bound,
    dir: &Bound,
    path: &Path,
    progress: &Progress,
) -> AppResult<Commit> {
    let _source = pin(src, false)?;
    let bytes = shortcut(src)?;
    progress.check()?;
    src.validate()?;
    dir.validate()?;
    let mut out = File::options()
        .create_new(true)
        .write(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
        .map_err(|e| e.to_string())?;
    let ok = out.write_all(&bytes).is_ok() && out.flush().is_ok();
    let created = dir.child(path);
    drop(out);
    if ok
        && let Ok(entry) = created
        && let Ok(_guard) = pin(&entry, false)
        && read_link(path).is_ok_and(|p| p == Path::new(&src.source))
        && src.valid()
        && !same(src, &entry)
    {
        return Ok(Commit::Done(entry));
    }
    Ok(Commit::Uncertain("未能核对快捷方式".into()))
}
