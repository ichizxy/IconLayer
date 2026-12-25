//! Only open directories have subscriptions. Two tabs can share a listing,
//! but not a selection, scroll position, destination or navigation history.
use super::*;
use std::sync::{
    Mutex, Weak,
    atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    mpsc,
};

#[derive(Default)]
pub(super) struct Sources {
    tx: Option<mpsc::Sender<Task>>,
    cache: HashMap<String, Weak<Feed>>,
}

pub(super) struct Feed {
    pub folder: Folder,
    tx: Option<mpsc::Sender<Task>>,
    refresh: AtomicBool,
    result: Mutex<Option<Result<Arc<Files>, &'static str>>>,
}

enum Task {
    Subscribe(Weak<Feed>),
    Sort(Weak<SortJob>),
}

pub(super) struct SortJob {
    files: Arc<Files>,
    sizes: HashMap<usize, u64>,
    field: Sort,
    pub done: Mutex<Option<Vec<usize>>>,
}

impl SortJob {
    pub fn sort(files: &Files, sizes: &HashMap<usize, u64>, field: Sort, order: &mut [usize]) {
        crate::model::sort_with_sizes(order, &files.items, field, true, |i| {
            files.items[i].size.or_else(|| sizes.get(&i).copied())
        });
    }
}

impl Feed {
    pub fn sorted(
        &self,
        files: &Arc<Files>,
        sizes: &HashMap<usize, u64>,
        field: Sort,
    ) -> Option<Arc<SortJob>> {
        let job = Arc::new(SortJob {
            files: files.clone(),
            sizes: if field.default_order() == Sort::Size {
                sizes.clone()
            } else {
                HashMap::new()
            },
            field,
            done: Mutex::default(),
        });
        self.tx
            .as_ref()?
            .send(Task::Sort(Arc::downgrade(&job)))
            .ok()?;
        Some(job)
    }
    pub fn refresh(&self) {
        self.refresh.store(true, Relaxed);
    }
    pub fn latest(&self) -> Option<Result<Arc<Files>, &'static str>> {
        self.result.try_lock().ok()?.clone()
    }
}

pub(super) struct Files {
    pub root: Bound,
    pub base: usize,
    pub rows: Vec<Bound>,
    pub items: Vec<LayoutItem>,
    pub names: Vec<String>,
    pub order: Vec<usize>,
    pub directories: Vec<usize>,
}

impl Files {
    pub fn index(&self, key: usize) -> Option<usize> {
        key.checked_sub(self.base).filter(|&i| i < self.rows.len())
    }
}

// Never give a Shell request for a former occupant the ID of a new one.
static NEXT: AtomicUsize = AtomicUsize::new(1 << 30);

fn read(root: Bound, live: &Weak<Feed>) -> Result<Arc<Files>, &'static str> {
    let dir = root;
    let _lease = dir.lock_directory().map_err(|_| "无法访问此文件夹")?;
    let mut entries = Vec::new();
    dir.visit_children(|row, name| {
        if live.strong_count() == 0 {
            return false;
        }
        entries.push((row, name));
        true
    })
    .map_err(|_| "无法读取此文件夹")?;
    if live.strong_count() == 0 {
        return Err("已关闭");
    }
    if !dir.valid() {
        return Err("目录已被替换");
    }
    // Stable storage order lets the UI remap only the previously selected
    // rows by binary search, even when the catalog order changes.
    entries.sort_unstable_by(|a, b| a.0.source.cmp(&b.0.source));
    let (rows, names): (Vec<_>, Vec<_>) = entries.into_iter().unzip();
    let items: Vec<_> = rows
        .iter()
        .zip(&names)
        .map(|(row, name)| row.file_facts(name))
        .collect();
    let directories = rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| {
            row.version
                .is_some_and(|v| v.is_directory() && v.local())
                .then_some(i)
        })
        .collect();
    let mut order: Vec<_> = (0..rows.len()).collect();
    crate::model::sort_with_sizes(&mut order, &items, Sort::Name, true, |i| items[i].size);
    order.sort_by_key(|&i| items[i].kind != "1");
    Ok(Arc::new(Files {
        root: dir,
        base: NEXT.fetch_add(rows.len() + 1, Relaxed),
        rows,
        items,
        names,
        order,
        directories,
    }))
}

impl Sources {
    pub fn get(&mut self, folder: &Folder) -> Arc<Feed> {
        if let Some(feed) = self.cache.get(&folder.path).and_then(Weak::upgrade)
            && feed.folder == *folder
        {
            return feed;
        }
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel();
            if std::thread::Builder::new()
                .name("folder-views".into())
                .spawn(move || run(rx))
                .is_ok()
            {
                self.tx = Some(tx);
            }
        }
        let feed = Arc::new(Feed {
            tx: self.tx.clone(),
            folder: folder.clone(),
            refresh: AtomicBool::new(true),
            result: Mutex::default(),
        });
        let weak = Arc::downgrade(&feed);
        self.cache.retain(|_, f| f.strong_count() != 0);
        self.cache.insert(folder.path.clone(), weak.clone());
        if !self
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(Task::Subscribe(weak)).is_ok())
        {
            *feed.result.lock().unwrap() = Some(Err("无法启动目录服务"));
            self.tx = None;
        }
        feed
    }
}

struct Subscription {
    feed: Weak<Feed>,
    watch: Option<Watch>,
    next: Instant,
    root: Option<Bound>,
}

impl Subscription {
    fn tick(&mut self) -> bool {
        let Some(feed) = self.feed.upgrade() else {
            return false;
        };
        let force = feed.refresh.swap(false, Relaxed);
        let event = self.watch.as_mut().is_some_and(Watch::changed);
        let now = Instant::now();
        if !force && !event {
            if now < self.next {
                return true;
            }
            self.next = now + Duration::from_secs(3);
            if self.watch.as_ref().is_some_and(Watch::watching)
                && self.root.as_ref().is_some_and(Bound::valid)
            {
                return true;
            }
        }
        let folder = feed.folder.clone();
        drop(feed);
        let result = (|| {
            let root = verify(&folder).map_err(|_| "文件夹不可用或已被替换")?;
            if self.watch.as_ref().is_none_or(|w| !w.watching()) {
                self.watch = Some(Watch::folder(&root));
            }
            self.root = Some(root.clone());
            read(root, &self.feed)
        })();
        if result.is_err() {
            self.watch = None;
            self.root = None;
        }
        self.next = Instant::now() + Duration::from_secs(3);
        let Some(feed) = self.feed.upgrade() else {
            return false;
        };
        let mut guard = feed.result.lock().unwrap();
        if let (Some(Ok(a)), Ok(b)) = (&*guard, &result)
            && a.rows == b.rows
        {
            return true;
        }
        *guard = Some(result);
        true
    }
}

fn run(rx: mpsc::Receiver<Task>) {
    let mut active = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_millis(180)) {
            Ok(Task::Sort(job)) => {
                if let Some(job) = job.upgrade() {
                    let mut order = job.files.order.clone();
                    SortJob::sort(&job.files, &job.sizes, job.field, &mut order);
                    *job.done.lock().unwrap() = Some(order);
                }
            }
            Ok(Task::Subscribe(feed)) => active.push(Subscription {
                feed,
                watch: None,
                root: None,
                next: Instant::now(),
            }),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        active.retain_mut(Subscription::tick);
    }
}
