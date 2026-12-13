use super::*;
use crate::shell;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File},
    io::Write,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::PathBuf,
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::HANDLE, Storage::FileSystem::*, System::Com::*, UI::Shell::*},
    core::{HSTRING, Interface},
};

// An in-root child can otherwise be redirected through a replacement of an
// intermediate ancestor, even when the final directory itself is pinned.
pub(super) fn guard_directory(dir: &Bound) -> AppResult<Vec<File>> {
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

pub(super) fn volume(item: &Bound) -> AppResult<u64> {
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
    // An atomic rename by handle cannot replace an existing destination.
    // It also refuses cross-volume copy+delete, which has no such guarantee.
    let file = pin(src, true)?;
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
        check()?;
        dir.validate()?;
        src.validate()?;
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            info.cast(),
            size as u32,
        )
        .map_err(shell::error)?;
    }
    drop(file);
    Ok(
        if vacant(Path::new(&src.source)) && dir.child(path).is_ok_and(|dst| same(src, &dst)) {
            ResultItem::Complete
        } else {
            ResultItem::Uncertain
        },
    )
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

fn destination(src: &Path, folder: &Path, duplicate: bool, link: bool) -> AppResult<PathBuf> {
    let name = src.file_name().ok_or("无效的源")?;
    if !duplicate && !link {
        return Ok(folder.join(name));
    }
    for n in 1..1000 {
        let mut leaf = if link {
            name.to_owned()
        } else {
            src.file_stem().unwrap_or(name).to_owned()
        };
        leaf.push(if link { " - 快捷方式" } else { " - 副本" });
        if n > 1 {
            leaf.push(format!(" ({n})"))
        }
        if link {
            leaf.push(".lnk")
        } else if let Some(ext) = src.extension() {
            leaf.push(".");
            leaf.push(ext);
        }
        let target = folder.join(leaf);
        if vacant(&target) {
            return Ok(target);
        }
    }
    Err("重名冲突".into())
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
    fn read(path: &Path, check: Validate<'_>) -> AppResult<Self> {
        let mut out = Self::default();
        let mut next = vec![path.to_owned()];
        let start = Instant::now();
        while let Some(item) = next.pop() {
            if out.locks.len().is_multiple_of(16) {
                check()?;
                if start.elapsed() > Duration::from_millis(400) {
                    return Err("目录检查超时".into());
                }
            }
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
                    if out.locks.len() + next.len() >= 4096 {
                        return Err("目录过大，无法安全锁定全部子项".into());
                    }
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

    fn current(&self) -> bool {
        self.folders
            .iter()
            .all(|d| snapshot::stamp(&d.source) == d.version)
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
fn perform(op: &IFileOperation, _sink: &IFileOperationProgressSink) -> AppResult<Performed> {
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
    owner: Option<HWND>,
    src: &Bound,
    dir: &Bound,
    path: &Path,
    check: Validate<'_>,
    run: impl FnOnce(&IFileOperation, &IFileOperationProgressSink) -> AppResult<Performed>,
) -> AppResult<ResultItem> {
    let before = Inventory::read(Path::new(&src.source), check)?;
    let receipt = receipt::Receipt::default();
    let sink = receipt.sink(Path::new(&src.source), Path::new(&dir.source));
    unsafe {
        let op: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).map_err(shell::error)?;
        let dialog = if let Some(hwnd) = owner {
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
        check()?;
        src.validate()?;
        dir.validate()?;
        if !vacant(path) || !before.current() {
            return Err("目标已存在或目录已变化".into());
        }
        match run(&op, &sink)? {
            Performed::Finished => {}
            Performed::Aborted => return Ok(ResultItem::Aborted),
            Performed::Unconfirmed => return Ok(ResultItem::Uncertain),
        }
    }
    let Some(created) = receipt.take() else {
        return Ok(ResultItem::Uncertain);
    };
    // Account for Shell's actual output, never a competing entry that
    // happens to occupy the originally requested name.
    Ok(
        if dir.valid()
            && src.valid()
            && before.current()
            && created.current()
            && dir.child(&created.path).is_ok_and(|dst| !same(src, &dst))
            && Inventory::read(&created.path, check)
                .is_ok_and(|after| after.entries == before.entries)
            && created.current()
        {
            if created.path == path {
                ResultItem::Complete
            } else {
                ResultItem::Renamed
            }
        } else {
            ResultItem::Uncertain
        },
    )
}

pub(super) fn batch(
    items: &[Bound],
    mut execute: impl FnMut(&Bound) -> AppResult<ResultItem>,
) -> Outcome {
    let mut out = Outcome::default();
    for src in items {
        let result = execute(src).unwrap_or(ResultItem::Failed);
        out.add(result);
        if matches!(result, ResultItem::Aborted | ResultItem::Uncertain) {
            break;
        }
    }
    out
}

fn transfer(
    owner: Option<HWND>,
    src: &Bound,
    dir: &Bound,
    cut: bool,
    link: bool,
    check: Validate<'_>,
) -> AppResult<ResultItem> {
    let parent = src.parent_directory()?;
    let _parent = guard_directory(&parent)?;
    let _dst = guard_directory(dir)?;
    let from = Path::new(&src.source);
    let folder = Path::new(&dir.source);
    let here = same(&parent, dir);
    if here && cut {
        return Err("目标与源相同".into());
    }
    let path = destination(from, folder, here, link)?;
    if !vacant(&path) {
        return Err("目标已存在".into());
    }
    if !link && src.version.is_some_and(|v| v.is_directory()) {
        for ancestor in folder.ancestors() {
            if same(src, &Bound::directory(ancestor)?) {
                return Err("不能传输至自身".into());
            }
        }
        if !cut {
            return copy_folder(owner, src, dir, &path, check, perform);
        }
    }
    if cut {
        return move_entry(src, dir, &path, check);
    }
    let source = pin(src, false)?;
    let bytes = if link { Some(shortcut(src)?) } else { None };
    check()?;
    src.validate()?;
    dir.validate()?;
    let success = if let Some(bytes) = bytes {
        let mut out = File::options()
            .create_new(true)
            .write(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .map_err(io_error)?;
        let ok = out.write_all(&bytes).is_ok() && out.flush().is_ok();
        drop(out);
        ok && dir
            .child(&path)
            .and_then(|entry| pin(&entry, false))
            .is_ok_and(|_guard| read_link(&path).is_ok_and(|p| p == from))
    } else {
        let size = source.metadata().map_err(io_error)?.len();
        let result = unsafe {
            CopyFileW(
                &HSTRING::from(&src.source),
                &HSTRING::from(path.as_os_str()),
                true,
            )
        };
        if result.is_err() && vacant(&path) {
            return Ok(ResultItem::Failed);
        }
        result.is_ok() && path.symlink_metadata().is_ok_and(|m| m.len() == size)
    };
    Ok(
        if success && src.valid() && dir.child(&path).is_ok_and(|dst| !same(src, &dst)) {
            ResultItem::Complete
        } else {
            ResultItem::Uncertain
        },
    )
}

impl Operations {
    pub(super) fn paste(&self, dir: &Bound, link: bool, check: Validate<'_>) -> AppResult<Outcome> {
        self.paste_with_volume(dir, link, check, &volume)
    }

    pub(super) fn paste_with_volume(
        &self,
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        volume: &dyn Fn(&Bound) -> AppResult<u64>,
    ) -> AppResult<Outcome> {
        let offer = self.offer()?;
        self.paste_offer(&offer, dir, link, check, volume, &|text| {
            self.prompt("确认移动", text)
        })
    }

    pub(super) fn paste_offer(
        &self,
        offer: &clipboard::Offer,
        dir: &Bound,
        link: bool,
        check: Validate<'_>,
        volume: &dyn Fn(&Bound) -> AppResult<u64>,
        confirm: &dyn Fn(&str) -> bool,
    ) -> AppResult<Outcome> {
        let cut = offer.cut && !link;
        let ready = || {
            check()?;
            if !offer.current() {
                return Err("剪贴板已改变".into());
            }
            dir.validate()
        };
        ready()?;
        if cut {
            let target = volume(dir)?;
            for src in &offer.items {
                if volume(src)? != target {
                    return Err("不支持跨卷剪切，请使用复制。源文件未移动。".into());
                }
            }
            // The first CF_HDROP only proves a path. Its current occupant
            // may not be the one the other program placed on the clipboard.
            if offer.sequence.is_some() {
                let text = Self::with_names(
                    format!(
                        "剪切后原项目可能已更换。移动以下路径当前的 {} 项？\n",
                        offer.items.len()
                    ),
                    &offer.items,
                )?;
                let text =
                    Self::with_names(format!("{text}\n\n移至："), std::slice::from_ref(dir))?;
                if !confirm(&text) {
                    return Ok(Outcome {
                        cancelled: true,
                        ..Default::default()
                    });
                }
                ready()?;
                if !unique(&offer.items) {
                    return Err("确认期间源已变化，请重新选择".into());
                }
            }
        }
        let owner = self.live.then_some(self.hwnd);
        let out = batch(&offer.items, |src| {
            ready()?;
            transfer(owner, src, dir, cut, link, &ready)
        });
        if cut && out.completed + out.uncertain > 0 {
            offer.consume(out.completed == offer.items.len())
        }
        Ok(out)
    }
}
