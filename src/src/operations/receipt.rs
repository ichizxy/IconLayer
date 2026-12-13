//! A successful PerformOperations is not a per-item receipt. In particular,
//! FOF_RENAMEONCOLLISION may put the copy beside a late namesake.
use crate::snapshot::{self, Bound, Stamp};
use std::{
    ffi::OsString,
    fs::File,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{Foundation::S_OK, System::Com::CoTaskMemFree, UI::Shell::*},
    core::{HRESULT, PCWSTR, Ref, Result, implement},
};

pub(super) struct Created {
    pub path: PathBuf,
    stamp: Stamp,
    _lock: File,
}

impl Created {
    fn capture(path: PathBuf) -> Option<Self> {
        let bound = Bound::directory(&path).ok()?;
        let lock = bound.lock_directory().ok()?;
        Some(Self {
            path,
            stamp: bound.version?,
            _lock: lock,
        })
    }
    pub fn current(&self) -> bool {
        snapshot::stamp(self.path.as_os_str()).is_some_and(|s| s.same_file(&self.stamp))
    }
}

pub(super) fn file_path(item: Ref<IShellItem>) -> Option<PathBuf> {
    unsafe {
        let value = item.as_ref()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = OsString::from_wide(value.as_wide());
        CoTaskMemFree(Some(value.0.cast()));
        Some(path.into())
    }
}

#[derive(Default)]
struct Report {
    received: bool,
    entry: Option<Created>,
}

#[derive(Clone, Default)]
pub(super) struct Receipt(Arc<Mutex<Report>>);
impl Receipt {
    pub fn sink(&self, source: &Path, dir: &Path) -> IFileOperationProgressSink {
        Sink {
            source: source.into(),
            dir: dir.into(),
            receipt: self.clone(),
        }
        .into()
    }
    pub fn take(&self) -> Option<Created> {
        self.0.lock().ok()?.entry.take()
    }
}

#[implement(IFileOperationProgressSink)]
struct Sink {
    source: PathBuf,
    dir: PathBuf,
    receipt: Receipt,
}

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn PostCopyItem(
        &self,
        _flags: u32,
        source: Ref<IShellItem>,
        folder: Ref<IShellItem>,
        _name: &PCWSTR,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> Result<()> {
        // A directory copy can notify about its children as well. Only the
        // original root, a new object and the requested parent count.
        if file_path(source).as_ref() != Some(&self.source) {
            return Ok(());
        }
        let entry = if hr == S_OK && file_path(folder).as_ref() == Some(&self.dir) {
            file_path(created)
                .filter(|p| p.parent() == Some(self.dir.as_path()))
                .and_then(Created::capture)
        } else {
            None
        };
        if let Ok(mut report) = self.receipt.0.lock() {
            report.entry = if report.received { None } else { entry };
            report.received = true;
        }
        Ok(())
    }

    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}
