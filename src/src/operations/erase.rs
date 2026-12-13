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

fn empty_if_folder(item: &Bound) -> bool {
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
    drop(file);
    Ok(if absent(src) {
        ResultItem::Complete
    } else {
        ResultItem::Uncertain
    })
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

fn bin_receipt(src: &Bound, bin: &IShellItem, dest: &IShellItem) -> bool {
    let Some(path) = receipt::file_path(dest.into()).filter(|p| local_path(p)) else {
        return false;
    };
    let in_bin = |item: &IShellItem| unsafe {
        item.GetParent()
            .and_then(|p| p.Compare(bin, SICHINT_CANONICAL.0 as u32))
            .is_ok_and(|cmp| cmp == 0)
    };
    if !in_bin(dest) {
        // The filesystem provider returns the physical item, whose parent
        // is not the virtual Recycle Bin. Bind just that receipt in the bin.
        // Even unrelated names can parse, so require the exact path back.
        let Ok(member): windows::core::Result<IShellItem> =
            (unsafe { SHCreateItemFromRelativeName(bin, &HSTRING::from(path.as_os_str()), None) })
        else {
            return false;
        };
        if !in_bin(&member) || receipt::file_path((&member).into()).as_ref() != Some(&path) {
            return false;
        }
    }
    src.version
        .zip(snapshot::stamp(path.as_os_str()))
        .is_some_and(|(before, now)| now.local() && before.same_file(&now))
        && absent(src)
}

pub(super) fn recycle_result(
    src: &Bound,
    hr: HRESULT,
    bin: &IShellItem,
    dest: Option<&IShellItem>,
) -> AppResult<ResultItem> {
    if hr.is_err() || hr == COPYENGINE_S_USER_IGNORED {
        return recycle_error(hr, src.valid());
    }
    // RecycleItem can also return positive pending/retry statuses. Neither
    // the status alone nor a missing source is a completed recycle.
    Ok(
        if matches!(hr, S_OK | COPYENGINE_S_DONT_PROCESS_CHILDREN)
            && dest.is_some_and(|item| bin_receipt(src, bin, item))
        {
            ResultItem::Complete
        } else {
            ResultItem::Uncertain
        },
    )
}

fn recycle(parent: &Bound, src: &Bound, check: Validate<'_>) -> AppResult<ResultItem> {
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
        recycle_result(src, hr, &bin, dest.as_ref())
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

    pub(super) fn with_names(mut text: String, items: &[Bound]) -> AppResult<String> {
        for item in items {
            let path = item.source.to_str().ok_or("无法准确显示文件名")?;
            if path.contains([
                '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}',
                '\u{2068}', '\u{2069}',
            ]) {
                return Err("无法准确显示文件名".into());
            }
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
        Ok(batch(items, check, |src, check| {
            let parent = src.parent_directory()?;
            let _lock = transfer::guard_directory(&parent)?;
            check()?;
            src.validate()?;
            if delete && !empty_if_folder(src) {
                return Err("文件夹已不为空".into());
            }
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
                return transfer::move_entry(src, dest, &Path::new(&dest.source).join(name), check);
            }
            if delete {
                permanent(src, check)
            } else {
                recycle(&parent, src, check)
            }
        }))
    }
}
