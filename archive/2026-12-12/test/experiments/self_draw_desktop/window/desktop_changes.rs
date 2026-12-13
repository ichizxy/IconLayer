//! Coalesce Explorer's Shell notifications and direct writes in the desktop
//! roots. The view reconciles its inventory separately from icon pixels.
use super::folder_icons::watchable;
use crate::{
    Result,
    desktop::{NativeEntry, Pidl, ShellText},
    shell::recycle_bin,
};
use notify::{
    Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher, event::ModifyKind,
};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use windows::Win32::{
    Foundation::{HANDLE, HWND, LPARAM, WPARAM},
    UI::{
        Shell::{Common::ITEMIDLIST, *},
        WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};

const SHELL: u32 = WM_APP + 72;
pub(super) const FILES: u32 = WM_APP + 74;
const BIN_CONTENTS: u32 = WM_APP + 76;

#[derive(Default)]
pub(super) struct Changes {
    pub catalogue: bool,
    pub icons: BTreeSet<PathBuf>,
    pub rebind: BTreeSet<PathBuf>,
    pub possible_filter_change: BTreeSet<PathBuf>,
}

pub(super) struct RefreshBatch {
    pub reloaded: bool,
    pub icons: BTreeSet<PathBuf>,
    pub rebind: BTreeSet<PathBuf>,
}

impl Changes {
    fn shell_event(&mut self, event: SHCNE_ID, paths: impl IntoIterator<Item = PathBuf>) {
        self.catalogue = true;
        let changes_folder = matches!(event, SHCNE_RENAMEFOLDER | SHCNE_MKDIR | SHCNE_RMDIR);
        for path in paths {
            if changes_folder {
                self.rebind.insert(path.clone());
            }
            self.icons.insert(path);
        }
    }

    fn merge(&mut self, other: Changes) {
        self.catalogue |= other.catalogue;
        self.icons.extend(other.icons);
        self.rebind.extend(other.rebind);
        self.possible_filter_change
            .extend(other.possible_filter_change);
    }

    fn file_event(&mut self, event: Event) {
        let structural = matches!(
            event.kind,
            EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
        );
        // ReadDirectoryChangesW conflates data and attributes in Modify(Any).
        // Membership needs a separate proof, not an unconditional scan.
        let maybe_attributes = matches!(
            event.kind,
            EventKind::Modify(ModifyKind::Any | ModifyKind::Metadata(_))
        );
        self.catalogue |= structural;
        for path in event.paths {
            if maybe_attributes {
                self.possible_filter_change.insert(path.clone());
            }
            if structural {
                self.rebind.insert(path.clone());
                self.icons.insert(path);
            } else if path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("ico") || ext.eq_ignore_ascii_case("lnk")
            }) {
                self.icons.insert(path);
            }
        }
    }

    fn is_empty(&self) -> bool {
        !self.catalogue
            && self.icons.is_empty()
            && self.rebind.is_empty()
            && self.possible_filter_change.is_empty()
    }
}

unsafe fn notice_path(pidl: *const ITEMIDLIST) -> Option<PathBuf> {
    if pidl.is_null() {
        return None;
    }
    unsafe {
        let path = SHGetNameFromIDList(pidl, SIGDN_FILESYSPATH)
            .or_else(|_| SHGetNameFromIDList(pidl, SIGDN_DESKTOPABSOLUTEPARSING))
            .ok()
            .map(ShellText)?;
        Some(PathBuf::from(std::ffi::OsString::from_wide(
            path.0.as_wide(),
        )))
    }
}

// Shell notifications can arrive as sent messages, including inside a modal
// loop. Copy their meaning in the window procedure while the handle is valid.
pub(super) struct ShellInbox(HWND, Box<RefCell<Changes>>);

impl ShellInbox {
    pub fn attach(window: HWND) -> Result<Self> {
        use windows_sys::Win32::UI::Shell::SetWindowSubclass;
        let inbox = Self(window, Box::default());
        let cookie = inbox.cookie();
        if unsafe { SetWindowSubclass(window.0, Some(shell_message), cookie, cookie) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(inbox)
    }

    fn cookie(&self) -> usize {
        std::ptr::from_ref(&*self.1) as usize
    }

    pub fn drain(&self, into: &mut Changes) {
        into.merge(self.1.take());
    }
}

impl Drop for ShellInbox {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::UI::Shell::RemoveWindowSubclass(
                self.0.0,
                Some(shell_message),
                self.cookie(),
            );
        }
    }
}

unsafe extern "system" fn shell_message(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    w: usize,
    l: isize,
    _: usize,
    data: usize,
) -> isize {
    unsafe {
        if message != SHELL && message != BIN_CONTENTS {
            return windows_sys::Win32::UI::Shell::DefSubclassProc(hwnd, message, w, l);
        }
        let (mut pidls, mut event) = (std::ptr::null_mut(), 0);
        let lock =
            SHChangeNotification_Lock(HANDLE(w as _), l as u32, Some(&mut pidls), Some(&mut event));
        if !lock.is_invalid() {
            // A namespace provider can pump messages during name resolution;
            // do not borrow the inbox until the Shell calls have finished.
            let mut change = Changes::default();
            if message == BIN_CONTENTS {
                change.icons.insert(PathBuf::from(recycle_bin::PATH));
            } else {
                let paths = if pidls.is_null() {
                    [None, None]
                } else {
                    [notice_path(*pidls), notice_path(*pidls.add(1))]
                };
                change.shell_event(
                    SHCNE_ID(event as u32 & !SHCNE_INTERRUPT.0),
                    paths.into_iter().flatten(),
                );
            }
            let _ = SHChangeNotification_Unlock(lock);
            (&*(data as *const RefCell<Changes>))
                .borrow_mut()
                .merge(change);
        }
        0
    }
}

pub(super) struct ShellChanges(u32);
impl ShellChanges {
    pub fn desktop(window: HWND) -> Result<Self> {
        Self::folder(window, CSIDL_DESKTOP, SHELL)
    }

    pub fn recycle_bin(window: HWND) -> Result<Self> {
        Self::folder(window, CSIDL_BITBUCKET, BIN_CONTENTS)
    }

    fn folder(window: HWND, csidl: u32, message: u32) -> Result<Self> {
        let folder = Pidl(unsafe { SHGetSpecialFolderLocation(None, csidl as i32)? });
        Self::register(window, folder.0, message)
    }

    fn register(window: HWND, pidl: *mut ITEMIDLIST, message: u32) -> Result<Self> {
        let entry = SHChangeNotifyEntry {
            pidl,
            fRecursive: false.into(),
        };
        let kinds = SHCNE_CREATE
            | SHCNE_DELETE
            | SHCNE_MKDIR
            | SHCNE_RMDIR
            | SHCNE_RENAMEITEM
            | SHCNE_RENAMEFOLDER
            | SHCNE_UPDATEDIR
            | SHCNE_ATTRIBUTES
            | SHCNE_UPDATEITEM;
        let id = unsafe {
            SHChangeNotifyRegister(
                window,
                SHCNRF_ShellLevel | SHCNRF_NewDelivery,
                kinds.0 as i32,
                message,
                1,
                &entry,
            )
        };
        if id == 0 {
            return Err("无法监听桌面项目变化，未接管".into());
        }
        Ok(Self(id))
    }
}
impl Drop for ShellChanges {
    fn drop(&mut self) {
        unsafe {
            let _ = SHChangeNotifyDeregister(self.0);
        }
    }
}

pub(super) struct FileChanges {
    watcher: RecommendedWatcher,
    inbox: Arc<Mutex<Option<Changes>>>,
    roots: BTreeSet<PathBuf>,
}
impl FileChanges {
    pub fn new(window: HWND) -> Result<Self> {
        let inbox = Arc::new(Mutex::new(Some(Changes::default())));
        let pending = inbox.clone();
        let handle = window.0 as usize;
        let watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                let Ok(event) = event else { return };
                if matches!(event.kind, EventKind::Access(_)) {
                    return;
                }
                let Ok(mut inbox) = pending.lock() else {
                    return;
                };
                let Some(inbox) = inbox.as_mut() else {
                    return;
                };
                let wake = inbox.is_empty();
                inbox.file_event(event);
                // A wakeup can fail (for example, when the controller's queue
                // is full). The next health check still drains the same batch.
                if wake && !inbox.is_empty() {
                    let _ = unsafe {
                        PostMessageW(Some(HWND(handle as _)), FILES, WPARAM(0), LPARAM(0))
                    };
                }
            },
            Config::default(),
        )?;
        Ok(Self {
            watcher,
            inbox,
            roots: BTreeSet::new(),
        })
    }

    pub fn sync(&mut self, entries: &[NativeEntry]) {
        self.sync_roots(
            entries
                .iter()
                .filter(|entry| entry.filesystem)
                .filter_map(|entry| entry.path.parent()),
        );
    }

    fn sync_roots<'a>(&mut self, roots: impl IntoIterator<Item = &'a std::path::Path>) {
        let roots: BTreeSet<_> = roots.into_iter().collect();
        self.roots.retain(|root| {
            if roots.contains(root.as_path()) {
                true
            } else {
                let _ = self.watcher.unwatch(root);
                false
            }
        });
        for root in roots {
            if !self.roots.contains(root)
                && watchable(root)
                && self
                    .watcher
                    .watch(root, RecursiveMode::NonRecursive)
                    .is_ok()
            {
                self.roots.insert(root.to_owned());
            }
        }
    }

    pub fn read(&self, into: &mut Changes) {
        if let Ok(mut inbox) = self.inbox.lock()
            && let Some(inbox) = inbox.as_mut()
        {
            into.merge(std::mem::take(inbox));
        }
    }

    pub fn on_health_check(
        &self,
        pending: &mut Changes,
        reconcile: impl FnOnce(&Changes) -> Result<Option<bool>>,
    ) -> Result<Option<RefreshBatch>> {
        self.read(pending);
        let Some(reloaded) = reconcile(pending)? else {
            return Ok(None);
        };
        let Changes { icons, rebind, .. } = std::mem::take(pending);
        Ok(Some(RefreshBatch {
            reloaded,
            // A committed projection has already read every explicitly dirty
            // native icon. Retained images are reviewed in idle slices.
            icons: if reloaded { BTreeSet::new() } else { icons },
            rebind,
        }))
    }
}

impl Drop for FileChanges {
    fn drop(&mut self) {
        // notify stops its worker asynchronously. Close the delivery gate
        // under the same lock as PostMessage so no callback can post after
        // the controller is allowed to be destroyed and its HWND reused.
        if let Ok(mut inbox) = self.inbox.lock() {
            *inbox = None;
        }
    }
}

#[cfg(test)]
#[path = "desktop_changes/tests.rs"]
mod tests;
