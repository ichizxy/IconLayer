//! One nonrecursive notification hub per session. Only changed directory icons
//! schedule bounded Shell-cache retries; idle workers examine no directories.
use super::*;
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    collections::BTreeSet,
    os::windows::fs::MetadataExt,
    path::{Component, Prefix},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(super) const CHANGED: u32 = WM_APP + 73;
pub(super) const TIMER: usize = 26;
const DELAYS: [u64; 3] = [120, 300, 700];

#[derive(Default)]
struct Inbox {
    watched: BTreeSet<PathBuf>,
    dirty: BTreeSet<PathBuf>,
}

pub(super) struct FolderIcons {
    window: HWND,
    watcher: Option<RecommendedWatcher>,
    inbox: Arc<Mutex<Inbox>>,
    retry: BTreeMap<PathBuf, (Instant, usize)>,
    considered: BTreeSet<PathBuf>,
}

impl FolderIcons {
    pub(super) fn new(window: HWND) -> Self {
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let messages = inbox.clone();
        let address = window.0 as usize;
        let watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                let Ok(event) = event else { return };
                // Loading an icon must not induce its own invalidation loop.
                if matches!(event.kind, EventKind::Access(_)) {
                    return;
                }
                let Ok(mut inbox) = messages.lock() else {
                    return;
                };
                let empty = inbox.dirty.is_empty();
                for path in event.paths {
                    if let Some(parent) = path.parent().filter(|p| inbox.watched.contains(*p)) {
                        inbox.dirty.insert(parent.to_owned());
                    }
                }
                if empty
                    && !inbox.dirty.is_empty()
                    && unsafe {
                        PostMessageW(Some(HWND(address as _)), CHANGED, WPARAM(0), LPARAM(0))
                    }
                    .is_err()
                {
                    // HWND is closing. A later batch must not be permanently
                    // wedged behind a wake-up which was never posted.
                    inbox.dirty.clear();
                }
            },
            Config::default(),
        )
        .map_err(|_| eprintln!("文件夹缩略图无法初始化目录通知"))
        .ok();
        Self {
            window,
            watcher,
            inbox,
            retry: BTreeMap::new(),
            considered: BTreeSet::new(),
        }
    }

    pub(super) fn sync(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let paths: BTreeSet<_> = paths.into_iter().collect();
        if paths == self.considered {
            return;
        }
        self.retry.retain(|p, _| paths.contains(p));
        if let Some(watcher) = &mut self.watcher {
            let old = self
                .inbox
                .lock()
                .map_or_else(|_| BTreeSet::new(), |inbox| inbox.watched.clone());
            for path in old.difference(&paths) {
                if let Ok(mut inbox) = self.inbox.lock() {
                    inbox.watched.remove(path);
                    inbox.dirty.remove(path);
                }
                let _ = watcher.unwatch(path);
            }
            for path in paths.difference(&self.considered).filter(|p| watchable(p)) {
                if let Ok(mut inbox) = self.inbox.lock() {
                    inbox.watched.insert(path.clone());
                }
                if watcher.watch(path, RecursiveMode::NonRecursive).is_err() {
                    if let Ok(mut inbox) = self.inbox.lock() {
                        inbox.watched.remove(path);
                    }
                }
            }
        }
        self.considered = paths;
        self.arm_timer();
    }

    pub(super) fn changed(&mut self) {
        let paths = self.inbox.lock().map_or_else(
            |_| BTreeSet::new(),
            |mut inbox| std::mem::take(&mut inbox.dirty),
        );
        for path in paths {
            self.invalidate(path);
        }
    }

    pub(super) fn invalidate(&mut self, path: PathBuf) {
        if self.considered.contains(&path) {
            self.retry
                .insert(path, (Instant::now() + Duration::from_millis(DELAYS[0]), 0));
            self.arm_timer();
        }
    }

    pub(super) fn due(&mut self) -> Vec<PathBuf> {
        let now = Instant::now();
        let mut due = Vec::new();
        self.retry.retain(|path, (deadline, attempt)| {
            if now < *deadline {
                return true;
            }
            due.push(path.clone());
            *attempt += 1;
            if let Some(ms) = DELAYS.get(*attempt) {
                *deadline = now + Duration::from_millis(*ms);
                true
            } else {
                false
            }
        });
        self.arm_timer();
        due
    }

    fn arm_timer(&self) {
        unsafe {
            if let Some(next) = self.retry.values().map(|(at, _)| *at).min() {
                let delay = (next.saturating_duration_since(Instant::now()).as_millis() + 1) as u32;
                SetTimer(Some(self.window), TIMER, delay, None);
            } else {
                let _ = KillTimer(Some(self.window), TIMER);
            }
        }
    }
}

impl Drop for FolderIcons {
    fn drop(&mut self) {
        // Stop callbacks before a HWND can be destroyed or recycled.
        self.watcher.take();
        unsafe {
            let _ = KillTimer(Some(self.window), TIMER);
        }
    }
}

fn watchable(path: &Path) -> bool {
    // Only top-level local filesystem folders, not network, virtual, offline
    // or reparse targets. Do not enumerate any children to watch a folder.
    let drive = match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(c) | Prefix::VerbatimDisk(c) => c,
            _ => return false,
        },
        _ => return false,
    };
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    use windows_sys::Win32::{
        Storage::FileSystem::GetDriveTypeW, System::WindowsProgramming::DRIVE_FIXED,
    };
    (unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_FIXED)
        && fs::symlink_metadata(path)
            .is_ok_and(|meta| meta.is_dir() && meta.file_attributes() & (0x400 | 0x1000) == 0)
}
