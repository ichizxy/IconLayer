//! Only the idle host publishes measurements. Worker tickets belong to one
//! real directory, never a row number, generation, or path alone.
mod cache;
mod journal;
mod tree;
use cache::Cache;
use journal::{Cursor, Journal};
#[cfg(test)]
mod tests;
mod watch;

use super::Surface;
use crate::{
    model::{Desktop, Sort},
    shelf::Layout,
    snapshot::{self, Listing, Stamp},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};
use tree::Tree;
use watch::Watch;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
};

const PENDING: u64 = u64::MAX;
const UNKNOWN: u64 = PENDING - 1;
const PERIOD: Duration = Duration::from_millis(200);

struct Value {
    bytes: AtomicU64,
    active: AtomicBool,
}
struct Ticket {
    stamp: Stamp,
    value: Arc<Value>,
    last: Instant,
}

#[derive(Default)]
pub(super) struct Service {
    tickets: HashMap<PathBuf, Ticket>,
    sender: Option<mpsc::SyncSender<Job>>,
    full: bool,
    next: Option<Instant>,
}

impl Surface {
    pub(super) fn refresh_folder_sizes(&self) {
        if !self.activity.ready()
            || self.controller.active()
            || self.pending_rename.borrow().is_some()
        {
            return;
        }
        let mut s = self.state.borrow_mut();
        if s.mouse().held()
            || s.desktop.board.capturing()
            || s.desktop.dragging()
            || s.settings_open
            || s.canvas.editing.is_some()
            || s.rescan_pending()
        {
            return;
        }
        let active = !s.suspended && s.desktop.view().visible && !s.source().incomplete();
        if s.poll_folder_sizes(active, Instant::now()) {
            drop(s);
            self.redraw();
            self.sync_access();
        }
    }
}

impl Service {
    fn queue(&mut self, path: &Path, stamp: Stamp, now: Instant) -> Option<&Ticket> {
        if !self
            .tickets
            .get(path)
            .is_some_and(|t| t.stamp.same_file(&stamp))
        {
            if self.full {
                return None;
            }
            let value = Arc::new(Value {
                bytes: AtomicU64::new(PENDING),
                active: AtomicBool::new(true),
            });
            if self.sender.is_none() {
                let (tx, rx) = mpsc::sync_channel(64);
                let personal = crate::session::personal();
                std::thread::Builder::new()
                    .name("folder-sizes".into())
                    .spawn(move || worker(rx, personal))
                    .ok()?;
                self.sender = Some(tx);
            }
            let job = Job {
                path: path.to_owned(),
                stamp,
                result: Arc::downgrade(&value),
            };
            match self.sender.as_ref()?.try_send(job) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(_)) => {
                    self.full = true;
                    return None;
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.sender = None;
                    self.tickets.clear();
                    return None;
                }
            }
            self.tickets.insert(
                path.to_owned(),
                Ticket {
                    stamp,
                    value,
                    last: now,
                },
            );
        }
        let ticket = self.tickets.get_mut(path)?;
        ticket.last = now;
        ticket.value.active.store(true, Relaxed);
        Some(ticket)
    }

    pub(super) fn measure(
        &mut self,
        path: &Path,
        stamp: Stamp,
        now: Instant,
    ) -> Option<Option<u64>> {
        match self.queue(path, stamp, now)?.value.bytes.load(Relaxed) {
            PENDING => None,
            UNKNOWN => Some(None),
            n => Some(Some(n)),
        }
    }

    pub(super) fn poll(
        &mut self,
        d: &mut Desktop,
        listing: &Listing,
        active: bool,
        now: Instant,
        browser: &mut super::browser::Browser,
        canvas: &crate::render::Canvas,
    ) -> bool {
        if self.next.is_some_and(|next| next > now) {
            return false;
        }
        self.next = Some(now + PERIOD);
        self.full = false;
        let measured = active && browser.measure(canvas, self, now);
        let mut updates = Vec::new();
        for f in d.board.frames().iter().filter(|f| {
            active
                && !canvas.directories.contains_key(&f.active)
                && !f.collapsed
                && ((f.style.layout == Layout::Details && f.style.columns.shows(Sort::Size))
                    || matches!(f.sort, Some(Sort::Size | Sort::SizeDescending)))
        }) {
            let sorted = matches!(f.sort, Some(Sort::Size | Sort::SizeDescending));
            // Visible rows have priority. Only sorting needs offscreen sizes.
            let ids = f.slots.iter().map(|s| s.id).chain(
                sorted
                    .then(|| d.board.page_items(f.active))
                    .into_iter()
                    .flatten()
                    .copied(),
            );
            for id in ids {
                let Some(stamp) = listing
                    .version(id)
                    .filter(|s| s.is_directory() && s.local())
                else {
                    continue;
                };
                let path = Path::new(&listing.items()[id].source);
                let Some(ticket) = self.queue(path, stamp, now) else {
                    continue;
                };
                let bytes = match ticket.value.bytes.load(Relaxed) {
                    PENDING => continue,
                    UNKNOWN => None,
                    n => Some(n),
                };
                if bytes != d.board.folder_size(id) || d.board.size_hint(id).is_some() {
                    updates.push((id, bytes));
                }
            }
        }
        // Short tab switches keep the index and its outstanding notification.
        // A paused ticket issues no reads. Dropping it cancels queued work.
        self.tickets.retain(|_, t| {
            if t.last != now {
                t.value.active.store(false, Relaxed);
            }
            now.duration_since(t.last) < Duration::from_secs(30)
        });
        if self.tickets.is_empty() {
            self.sender = None;
        }
        d.update_folder_sizes(&updates);
        measured || !updates.is_empty()
    }
}

struct Job {
    path: PathBuf,
    stamp: Stamp,
    result: Weak<Value>,
}

impl Job {
    fn live(&self) -> bool {
        self.result
            .upgrade()
            .is_some_and(|v| v.active.load(Relaxed))
    }
    fn valid(&self) -> bool {
        snapshot::stamp(self.path.as_os_str())
            .is_some_and(|s| s.is_directory() && s.local() && s.same_file(&self.stamp))
    }
}

struct Root {
    job: Job,
    watch: Option<Watch>,
    tree: Tree,
    cursor: Option<Cursor>,
    retry: Instant,
    changed: bool,
    allow_watch: bool,
    failures: u32,
}

impl Root {
    fn new(mut job: Job) -> Self {
        // This is the worker, not the window. The native verbatim prefix
        // keeps nested paths beyond MAX_PATH addressable by Win32.
        if job.valid()
            && let Ok(path) = job.path.canonicalize()
        {
            job.path = path;
        }
        Self {
            job,
            watch: None,
            tree: Tree::default(),
            cursor: None,
            retry: Instant::now(),
            changed: false,
            allow_watch: true,
            failures: 0,
        }
    }

    fn update(&mut self, cache: &mut Cache) -> Result<(), ()> {
        let job = &self.job;
        let live = || job.live();
        if let Some(watch) = &mut self.watch {
            let Some(batch) = watch.poll() else {
                return Ok(());
            };
            let mut changes = batch?;
            // A single edit can complete several native reads. Merge the
            // pending tail before touching any of its parent directories.
            for _ in 0..8 {
                let Some(more) = watch.poll() else { break };
                for (path, rename) in more? {
                    *changes.entry(path).or_default() |= rename;
                }
            }
            if !job.valid() {
                return Err(());
            }
            self.tree.apply(&job.path, changes, &live)?;
            self.changed = true;
        } else {
            if Instant::now() < self.retry {
                return Ok(());
            }
            if !job.valid() {
                return Err(());
            }
            if self.allow_watch {
                self.watch = Watch::new(&job.path);
            }
            let journal = Journal::open(&job.path);
            let key = job.stamp.directory_key();
            self.cursor = journal.as_ref().map(|j| j.end);
            let root_id = key.map_or(0, |k| k[1]);
            // The checkpoint is taken BEFORE enumeration: overlapping changes
            // are replayed rather than silently advanced past on restart.
            if let Some((tree, dirty)) = key
                .zip(journal.as_ref())
                .and_then(|(k, j)| cache.resume(k, j, &live))
            {
                self.tree = tree;
                self.tree.repair(&job.path, root_id, Some(dirty), &live)?;
            } else {
                self.tree.repair(&job.path, root_id, None, &live)?;
            }
            self.changed = true;
            self.retry = Instant::now() + Duration::from_secs(60);
        }
        if !job.valid() {
            return Err(());
        }
        self.failures = 0;
        if let Some(slot) = job.result.upgrade() {
            slot.bytes.store(self.tree.total, Relaxed);
        }
        Ok(())
    }

    fn tick(&mut self, cache: &mut Cache) {
        if self.job.live() && self.update(cache).is_err() {
            self.watch = None;
            self.changed = false;
            self.tree = Tree::default();
            if let Some(slot) = self.job.result.upgrade() {
                slot.bytes.store(UNKNOWN, Relaxed);
            }
            self.retry = Instant::now() + Duration::from_secs(3 << self.failures.min(6));
            self.failures = self.failures.saturating_add(1);
        }
    }

    fn save(&mut self, cache: &mut Cache) {
        if std::mem::take(&mut self.changed)
            && let Some(cursor) = self.cursor
            && let Some(key) = self.job.stamp.directory_key()
        {
            cache.put(key, cursor, &self.tree);
        }
    }
}

fn worker(rx: mpsc::Receiver<Job>, personal: bool) {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
    let mut cache = Cache::open(
        personal
            .then(crate::fixture::local_data)
            .and_then(Result::ok),
    );
    let mut roots = Vec::new();
    let mut save_at = Instant::now() + Duration::from_millis(800);
    loop {
        let mut quit = false;
        match rx.recv_timeout(PERIOD) {
            Ok(job) => {
                if job.result.strong_count() != 0 {
                    let mut root = Root::new(job);
                    // Bound native events and nonpaged notification buffers.
                    root.allow_watch = roots.len() < 128;
                    root.tick(&mut cache);
                    roots.push(root);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => quit = true,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                roots.retain_mut(|root| {
                    if root.job.result.strong_count() == 0 {
                        root.save(&mut cache);
                        return false;
                    }
                    root.tick(&mut cache);
                    true
                });
            }
        }
        if quit || Instant::now() >= save_at {
            for root in &mut roots {
                root.save(&mut cache);
            }
            cache.flush();
            save_at = Instant::now() + Duration::from_secs(10);
        }
        if quit {
            return;
        }
    }
}
