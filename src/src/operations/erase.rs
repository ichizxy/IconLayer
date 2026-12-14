use super::*;
use crate::{fixture, shell};
use std::{fs, os::windows::io::AsRawHandle, path::PathBuf};
use windows::{
    Win32::{
        Foundation::{
            E_ABORT, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, ERROR_FILE_EXISTS,
            ERROR_OPERATION_ABORTED, ERROR_SHARING_VIOLATION, HANDLE, S_OK,
        },
        Storage::FileSystem::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HRESULT, HSTRING, Interface},
};

#[derive(Clone)]
pub(super) struct Substitute {
    scope: PathBuf,
    bin: Bound,
    confirmed: Bound,
    confirm: bool,
}

pub(super) fn empty_if_folder(item: &Bound) -> bool {
    if !item.version.is_some_and(|v| v.is_directory()) {
        return true;
    }
    let Ok(_guard) = transfer::guard_directory(item) else {
        return false;
    };
    fs::read_dir(&item.source).is_ok_and(|mut d| d.next().is_none())
}

fn absent(item: &Bound) -> bool {
    vacant(Path::new(&item.source))
}

fn permanent(src: &Bound, check: Validate<'_>) -> AppResult<ResultItem> {
    let file = transfer::pin(src, true)?;
    check()?;
    src.validate()?;
    // FILE_DISPOSITION_INFO never recursively removes children. Retain the
    // validated handle throughout and do not "help" by clearing attributes.
    retire(&file)?;
    drop(file);
    Ok(if absent(src) {
        ResultItem::Complete
    } else {
        ResultItem::Uncertain
    })
}

pub(super) fn retire(file: &fs::File) -> AppResult<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
        .map_err(shell::error)?;
    }
    Ok(())
}

// Cancellation and unknown provider failures terminate the entire command.
// Only definite per-item collisions may leave a later item eligible.
pub(super) fn recycle_error(hr: HRESULT, source_intact: bool) -> AppResult<ResultItem> {
    if [
        E_ABORT,
        COPYENGINE_E_USER_CANCELLED,
        COPYENGINE_E_CANCELLED,
        COPYENGINE_S_USER_IGNORED,
        HRESULT::from_win32(ERROR_CANCELLED.0),
        HRESULT::from_win32(ERROR_OPERATION_ABORTED.0),
    ]
    .contains(&hr)
    {
        return Ok(if source_intact {
            ResultItem::Cancelled
        } else {
            ResultItem::Aborted
        });
    }
    if !source_intact {
        return Ok(ResultItem::Uncertain);
    }
    if [
        ERROR_FILE_EXISTS,
        ERROR_ALREADY_EXISTS,
        ERROR_SHARING_VIOLATION,
    ]
    .into_iter()
    .any(|e| HRESULT::from_win32(e.0) == hr)
    {
        return Ok(ResultItem::Failed);
    }
    Err("回收站无法接收，操作已停止".into())
}

// Only the returned Shell member can authorize a restore. The receipt path
// is for identity checks, never a source for a filesystem rename.
#[derive(Clone)]
pub(super) struct Bin {
    pub item: Bound,
    bin: IShellItem,
    member: IShellItem,
}

fn in_bin(bin: &IShellItem, item: &IShellItem) -> bool {
    unsafe {
        item.GetParent()
            .and_then(|p| p.Compare(bin, SICHINT_CANONICAL.0 as u32))
            .is_ok_and(|cmp| cmp == 0)
    }
}

fn bin_receipt(src: &Bound, bin: &IShellItem, dest: &IShellItem) -> Option<Bin> {
    let path = receipt::file_path(dest.into()).filter(|p| local_path(p))?;
    let member = if in_bin(bin, dest) {
        dest.clone()
    } else {
        // The filesystem provider returns the physical item, whose parent
        // is not the virtual Recycle Bin. Bind just that receipt in the bin.
        // Even unrelated names can parse, so require the exact path back.
        let member: IShellItem =
            unsafe { SHCreateItemFromRelativeName(bin, &HSTRING::from(path.as_os_str()), None) }
                .ok()?;
        if !in_bin(bin, &member) || receipt::file_path((&member).into()).as_ref() != Some(&path) {
            return None;
        }
        member
    };
    let item = Bound::capture(&path).ok()?;
    (item.version?.local() && same(src, &item) && absent(src)).then(|| Bin {
        item,
        bin: bin.clone(),
        member,
    })
}

#[cfg(test)]
pub(super) fn recycle_result(
    src: &Bound,
    hr: HRESULT,
    bin: &IShellItem,
    dest: Option<&IShellItem>,
) -> AppResult<ResultItem> {
    Ok(received(src, hr, bin, dest)?.0)
}

type Recycled = (ResultItem, Option<Bin>);
fn received(
    src: &Bound,
    hr: HRESULT,
    bin: &IShellItem,
    dest: Option<&IShellItem>,
) -> AppResult<Recycled> {
    if hr.is_err() || hr == COPYENGINE_S_USER_IGNORED {
        return Ok((recycle_error(hr, src.valid())?, None));
    }
    // RecycleItem can also return positive pending/retry statuses. Neither
    // the status alone nor a missing source is a completed recycle.
    if matches!(hr, S_OK | COPYENGINE_S_DONT_PROCESS_CHILDREN)
        && let Some(ticket) = dest.and_then(|item| bin_receipt(src, bin, item))
    {
        Ok((ResultItem::Complete, Some(ticket)))
    } else {
        Ok((ResultItem::Uncertain, None))
    }
}

fn recycle(parent: &Bound, src: &Bound, check: Validate<'_>) -> AppResult<Recycled> {
    unsafe {
        // DeleteItem, even with undo flags, may permanently delete. Request
        // recycling directly. A missing provider or bin is a refusal.
        let provider: ITransferSource = transfer::shell_item(parent)?
            .BindToHandler(None, &BHID_Transfer)
            .map_err(shell::error)?;
        let bin: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)
                .map_err(shell::error)?;
        let item = transfer::shell_item(src)?;
        check()?;
        parent.validate()?;
        src.validate()?;
        // Preserve the exact HRESULT rather than collapsing all nonnegative
        // statuses into Ok. The out parameter owns the returned interface.
        let mut dest: Option<IShellItem> = None;
        let hr = (provider.vtable().RecycleItem)(
            provider.as_raw(),
            item.as_raw(),
            bin.as_raw(),
            TSF_NORMAL.0 as u32,
            (&raw mut dest).cast(),
        );
        received(src, hr, &bin, dest.as_ref())
    }
}

impl Bin {
    pub(super) fn provider(&self) -> AppResult<ITransferSource> {
        unsafe { self.bin.BindToHandler(None, &BHID_Transfer) }
            .map_err(|_| "回收容器不支持安全还原".into())
    }

    pub(super) fn restore(
        &self,
        dir: &Bound,
        path: &Path,
        check: Validate<'_>,
    ) -> AppResult<(ResultItem, Option<Bound>)> {
        let provider = self.provider()?;
        let folder = transfer::shell_item(dir)?;
        let name = HSTRING::from(path.file_name().ok_or("缺少原名称")?);
        if !in_bin(&self.bin, &self.member)
            || receipt::file_path((&self.member).into()).as_deref()
                != Some(Path::new(&self.item.source))
            || receipt::file_path((&folder).into()).as_deref() != Some(Path::new(&dir.source))
        {
            return Err("回收回执或原目录已变更".into());
        }
        check()?;
        dir.validate()?;
        self.item.validate()?;
        if !vacant(path) {
            return Err("原位置已被占用".into());
        }
        let mut dest: Option<IShellItem> = None;
        // The BIN's transfer source, never the physical file's parent.
        // Do not retry as copy+delete, invoke a verb, or permit a merge.
        let hr = unsafe {
            (provider.vtable().MoveItem)(
                provider.as_raw(),
                self.member.as_raw(),
                folder.as_raw(),
                windows::core::PCWSTR(name.as_ptr()),
                TSF_FAIL_EXIST.0 as u32,
                (&raw mut dest).cast(),
            )
        };
        // The local provider also reports DONT_PROCESS_CHILDREN for a
        // finished file move. Neither code is sufficient without postconditions.
        if matches!(hr, S_OK | COPYENGINE_S_DONT_PROCESS_CHILDREN)
            && let Some(item) = dest
            && receipt::file_path((&item).into()).as_deref() == Some(path)
            && let Ok(after) = dir.child(path)
            && after.version == self.item.version
            && absent(&self.item)
        {
            return Ok((ResultItem::Complete, Some(after)));
        }
        if hr.is_err() || hr == COPYENGINE_S_USER_IGNORED {
            return Ok((recycle_error(hr, self.item.valid())?, None));
        }
        Ok((ResultItem::Uncertain, None))
    }
}

pub(super) fn batch(
    items: &[Bound],
    check: Validate<'_>,
    mut one: impl FnMut(&Bound, Validate<'_>) -> AppResult<ResultItem>,
) -> Outcome {
    let mut out = Outcome::default();
    for src in items {
        // Latch a denied lease even if a later check would succeed.
        let revoked = Cell::new(false);
        let guard = || {
            let result = check();
            if result.is_err() {
                revoked.set(true);
            }
            result
        };
        match one(src, &guard) {
            Ok(result) => {
                out.add(result);
                if !matches!(result, ResultItem::Complete | ResultItem::Failed) {
                    break;
                }
            }
            Err(_) if revoked.get() => {
                out.cancelled = true;
                break;
            }
            Err(_) => {
                out.failed += 1;
                break;
            }
        }
    }
    out
}

impl Operations {
    pub fn fixture(&self, root: &Bound, confirm: bool) -> AppResult<()> {
        let _running = self.enter()?;
        let path = Path::new(&root.source);
        let worker = std::env::args_os().nth(1).as_deref()
            == Some(std::ffi::OsStr::new("--check-operations-worker"));
        // The private gesture test binds the fixture root itself as its drop target.
        #[cfg(test)]
        let worker = worker || (!confirm && crate::check::operations::substitute(&root.source));
        if self.live || !crate::check::isolated() || !worker {
            return Err("需要隔离文件操作检查进程".into());
        }
        let target = fixture::target()?;
        let relative = path
            .strip_prefix(&target)
            .map_err(|_| "夹具必须位于构建目录")?;
        let prefix = format!("operations-{}-", std::process::id());
        if !(1..=2).contains(&relative.components().count())
            || !relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err("夹具层级无效".into());
        }
        let name = relative.iter().next().ok_or("缺少夹具")?;
        if !name.to_str().is_some_and(|s| s.starts_with(&prefix)) {
            return Err("夹具不属于本进程".into());
        }
        let scope = target.join(name);
        let _scope = Bound::directory(&scope)?.lock_directory()?;
        let _root = root.lock_directory()?;
        let bucket = |label: &str| -> AppResult<Bound> {
            let dest = path.join(label);
            if vacant(&dest) {
                fs::create_dir(&dest).map_err(|_| "夹具创建失败")?
            }
            Bound::directory(&dest)
        };
        self.substitute.replace(Some(Substitute {
            scope,
            bin: bucket("回收")?,
            confirmed: bucket("确认")?,
            confirm,
        }));
        Ok(())
    }

    pub(super) fn confirmation(items: &[Bound]) -> AppResult<String> {
        let text = format!("永久删除以下 {} 项？此操作不可恢复。\n", items.len());
        Self::with_names(text, items)
    }

    pub(super) fn display_path(path: &Path) -> AppResult<&str> {
        let path = path.to_str().ok_or("无法准确显示文件名")?;
        if path.contains([
            '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}',
            '\u{2068}', '\u{2069}',
        ]) {
            return Err("无法准确显示文件名".into());
        }
        Ok(path)
    }

    fn with_names(mut text: String, items: &[Bound]) -> AppResult<String> {
        for item in items {
            let path = Self::display_path(Path::new(&item.source))?;
            text.push('\n');
            text.push_str(path);
            if items.len() > 12 || text.encode_utf16().count() > 1200 {
                return Err("无法完整显示范围，请减少一次操作的项目".into());
            }
        }
        Ok(text)
    }

    pub(super) fn prompt(&self, title: &str, text: &str) -> bool {
        if !self.live {
            return false;
        }
        unsafe {
            MessageBoxW(
                Some(self.hwnd),
                &HSTRING::from(text),
                &HSTRING::from(title),
                MB_ICONWARNING | MB_YESNO | MB_DEFBUTTON2,
            ) == IDYES
        }
    }

    pub(super) fn erase(
        &self,
        items: &[Bound],
        delete: bool,
        check: Validate<'_>,
    ) -> AppResult<Outcome> {
        let substitute = self.substitute.borrow().clone();
        if !self.live && substitute.is_none() {
            return Err("没有可用的回收容器".into());
        }
        if delete {
            if !items.iter().all(empty_if_folder) {
                return Err("不能永久删除非空或不可访问的文件夹".into());
            }
            let text = Self::confirmation(items)?;
            if !substitute
                .as_ref()
                .map_or_else(|| self.prompt("永久删除", &text), |s| s.confirm)
            {
                return Ok(Outcome {
                    cancelled: true,
                    ..Default::default()
                });
            }
        }
        check()?;
        if !unique(items) {
            return Err("项目已改变，请重新选择".into());
        }
        let mut history = history::Batch::default();
        let out = batch(items, check, |src, check| {
            let parent = src.parent_directory()?;
            let _lock = transfer::guard_directory(&parent)?;
            check()?;
            src.validate()?;
            if delete && !empty_if_folder(src) {
                return Err("文件夹已不为空".into());
            }
            let eligible = !delete && empty_if_folder(src);
            let (status, receipt) = self.dispose(&parent, src, delete, check)?;
            if let Some(ticket) = receipt {
                history.add(
                    eligible
                        .then(|| history::Step::restore(Command::Recycle, src, parent, ticket))
                        .flatten(),
                );
            }
            Ok(status)
        });
        if out.changed() {
            self.remember(history);
        }
        Ok(out)
    }

    pub(super) fn dispose(
        &self,
        parent: &Bound,
        src: &Bound,
        delete: bool,
        check: Validate<'_>,
    ) -> AppResult<Recycled> {
        let substitute = self.substitute.borrow().clone();
        if let Some(s) = &substitute {
            let path = Path::new(&src.source);
            let relative = path.strip_prefix(&s.scope).map_err(|_| "项目越出夹具")?;
            if relative
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err("无效夹具路径".into());
            }
            let dest = if delete { &s.confirmed } else { &s.bin };
            let _dest = transfer::guard_directory(dest)?;
            let name = path.file_name().ok_or("缺少测试项目名称")?;
            let result =
                transfer::move_bound(src, dest, &Path::new(&dest.source).join(name), check)?;
            if !delete && let paste::Commit::Done(item) = result {
                let ticket = transfer::shell_item(dest)
                    .ok()
                    .zip(transfer::shell_item(&item).ok())
                    .and_then(|(bin, entry)| bin_receipt(src, &bin, &entry));
                return Ok(match ticket {
                    Some(receipt) => (ResultItem::Complete, Some(receipt)),
                    None => (ResultItem::Uncertain, None),
                });
            }
            return Ok((result.status(), None));
        }
        if !self.live {
            return Err("没有可用的回收容器".into());
        }
        if delete {
            Ok((permanent(src, check)?, None))
        } else {
            recycle(parent, src, check)
        }
    }
}
