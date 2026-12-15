//! Shell namespace + UI STA. Resolve icons and previews on a separate STA.
//! Requests belong to an immutable snapshot and size, not a grid location.
mod custom;
pub(crate) mod native;
mod objects;
mod overlay;
pub(crate) mod recycle;
pub mod view;
use crate::{
    AppResult, Item,
    icon::{Artwork, Store},
    pixels::{Dib, Image},
    snapshot::{self, Bound},
};
pub use objects::*;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::SIZE,
        System::{Ole::*, Registry::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, w},
};

pub struct Apartment;
impl Apartment {
    pub fn enter() -> AppResult<Self> {
        unsafe {
            OleInitialize(None).map_err(|e| e.to_string())?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() }
    }
}

pub fn single_click() -> bool {
    // SHELLFLAGSTATE::fDoubleClickInWebView is bit 5, not the SSF mask.
    let mut flags = SHELLFLAGSTATE::default();
    unsafe { SHGetSettings(&mut flags, SSF_DOUBLECLICKINWEBVIEW.0) };
    flags._bitfield & (1 << 5) == 0
}

fn explorer_option(name: PCWSTR) -> bool {
    unsafe {
        let mut value = 0u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut 4),
        )
        .is_ok()
            && value != 0
    }
}

pub fn live_preferences() -> (bool, bool) {
    (
        explorer_option(w!("AutoCheckSelect")),
        !explorer_option(w!("IconsOnly")),
    )
}

pub fn visibility() -> snapshot::Visibility {
    let mut flags = SHELLFLAGSTATE::default();
    unsafe { SHGetSettings(&mut flags, SSF_SHOWALLOBJECTS.0 | SSF_SHOWEXTENSIONS.0) };
    snapshot::Visibility {
        hidden: flags._bitfield & 1 != 0,
        extensions: flags._bitfield & 2 != 0,
        protected: explorer_option(w!("ShowSuperHidden")),
    }
}

type Key = (usize, i32);
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Icon,
    Thumbnail,
    Fallback,
}
struct Loaded {
    key: Key,
    image: Option<Image>,
    badge: overlay::Patch,
    kind: Kind,
}
const MAX_JOBS: usize = 256;
const MAX_IMAGES: usize = 8192;
const IMAGE_BYTES: usize = 64 << 20;

struct Cached {
    value: Loaded,
    serial: u64,
    reload: Reload,
}

#[derive(Clone, Copy)]
enum Reload {
    Idle,
    Now,
    Retry { at: Instant, step: usize },
}

enum Request {
    Image(Key, Bound),
    Custom(Key, Bound, Option<bool>, Artwork),
    BinIcon(Key, Option<bool>),
    BinState,
}

enum Reply {
    Image(Loaded),
    BinIcon(Loaded, Option<bool>),
    BinState(Option<bool>),
}

impl Loaded {
    fn bytes(&self) -> usize {
        self.image.as_ref().map_or(0, |i| i.data.len() * 4) + self.badge.bytes()
    }

    fn toggle_badge(&mut self) -> bool {
        self.image
            .as_mut()
            .is_some_and(|image| self.badge.toggle(image))
    }
}

pub struct Images {
    fallback: Image,
    custom: Option<AppResult<Store>>,
    badges: bool,
    pending: HashSet<Key>,
    ready: HashMap<Key, Cached>,
    bytes: usize,
    serial: u64,
    visible: HashSet<Key>,
    queue_full: bool,
    next_retry: Option<Instant>,
    sources: Vec<Bound>,
    generation: Arc<AtomicU64>,
    thumbnails: Arc<AtomicBool>,
    bin: Option<recycle::Watch>,
    tx: Option<SyncSender<(u64, Request)>>,
    worker: Option<thread::JoinHandle<()>>,
    rx: Receiver<(u64, Reply)>,
}

fn fallback() -> AppResult<Image> {
    stock_icon(SIID_DOCNOASSOC)
}

fn stock_icon(id: SHSTOCKICONID) -> AppResult<Image> {
    unsafe {
        let mut dib = Dib::new(48, 48)?;
        let mut stock = SHSTOCKICONINFO {
            cbSize: size_of::<SHSTOCKICONINFO>() as u32,
            ..Default::default()
        };
        SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_LARGEICON, &mut stock)
            .map_err(|e| e.to_string())?;
        let drawn = DrawIconEx(dib.dc, 0, 0, stock.hIcon, 48, 48, 0, None, DI_NORMAL);
        let _ = DestroyIcon(stock.hIcon);
        drawn.map_err(|e| e.to_string())?;
        Ok(dib.image())
    }
}

fn load(source: &OsString, key: Key, thumbnails: bool) -> Loaded {
    let name = HSTRING::from(source.as_os_str());
    let size = SIZE {
        cx: key.1,
        cy: key.1,
    };
    if let Ok(factory) =
        unsafe { SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(&name, None) }
    {
        for (kind, flags) in [
            (Kind::Thumbnail, SIIGBF_THUMBNAILONLY),
            (Kind::Icon, SIIGBF_ICONONLY),
        ] {
            if !thumbnails && kind == Kind::Thumbnail {
                continue;
            }
            if let Some(mut image) = unsafe { factory.GetImage(size, flags) }
                .ok()
                .and_then(Image::from_shell)
            {
                let badge = overlay::apply(&factory, &mut image);
                return Loaded {
                    key,
                    image: Some(image),
                    badge,
                    kind,
                };
            }
        }
    }
    Loaded {
        key,
        image: None,
        badge: Default::default(),
        kind: Kind::Fallback,
    }
}

fn local_folder(target: &Bound) -> bool {
    target
        .version
        .is_some_and(|v| v.local() && v.is_directory())
}

fn decode(target: &Bound, key: Key, load_item: impl FnOnce(&OsString) -> Loaded) -> Loaded {
    if target.valid() {
        let result = load_item(&target.source);
        if target.valid() {
            return result;
        }
    }
    Loaded {
        key,
        image: None,
        badge: Default::default(),
        kind: Kind::Fallback,
    }
}

impl Images {
    // A generated trial never hands paths to the Shell, not even asynchronously.
    // The stock document glyph is shared by all its generated text files.
    pub(crate) fn stock() -> AppResult<Self> {
        Ok(Self {
            fallback: fallback()?,
            custom: None,
            badges: true,
            sources: vec![],
            bin: None,
            generation: Arc::new(AtomicU64::new(0)),
            thumbnails: Arc::new(AtomicBool::new(false)),
            tx: None,
            worker: None,
            rx: mpsc::channel().1,
            pending: HashSet::new(),
            ready: HashMap::new(),
            bytes: 0,
            serial: 0,
            visible: HashSet::new(),
            queue_full: false,
            next_retry: None,
        })
    }

    // A stock-only canvas may supply its own artwork at projected cache
    // keys. Never let a sample mask a real listing or a pending Shell reply.
    pub(crate) fn cache_sample(&mut self, id: usize, px: i32, image: &Image) {
        let key = (id, px);
        if self.tx.is_some() || !self.sources.is_empty() || self.ready.contains_key(&key) {
            return;
        }
        if self.bytes >= IMAGE_BYTES {
            self.reclaim();
        }
        let value = Loaded {
            key,
            image: Some(image.clone()),
            badge: Default::default(),
            kind: Kind::Icon,
        };
        self.bytes += value.bytes();
        self.serial += 1;
        self.ready.insert(
            key,
            Cached {
                value,
                serial: self.serial,
                reload: Reload::Idle,
            },
        );
    }

    // One pinned folder in the copy-only sample. No per-file handler,
    // thumbnail worker or personal icon cache is needed for this view.
    pub(crate) fn copy_sample_folder(id: usize, px: i32) -> AppResult<Self> {
        let mut images = Self::stock()?;
        let value = Loaded {
            key: (id, px),
            image: Some(stock_icon(SIID_FOLDER)?),
            badge: Default::default(),
            kind: Kind::Icon,
        };
        images.bytes = value.bytes();
        images.serial = 1;
        images.ready.insert(
            value.key,
            Cached {
                value,
                serial: 1,
                reload: Reload::Idle,
            },
        );
        Ok(images)
    }

    pub fn new(items: &[Item], thumbnails: bool) -> AppResult<Self> {
        Self::bound(
            items
                .iter()
                .map(|i| Bound::item(i.source.clone(), snapshot::stamp(&i.source)))
                .collect(),
            thumbnails,
        )
    }

    pub fn bound(sources: Vec<Bound>, thumbnails: bool) -> AppResult<Self> {
        let images = Self::with_previews(sources, |_| true, recycle::occupied)?;
        images.thumbnails.store(thumbnails, Ordering::Release);
        Ok(images)
    }

    // Windows supplies the artwork for a populated folder as a thumbnail
    // of the folder itself. Never request individual document previews in
    // the read-only review, even when the user's Explorer shows them.
    pub(crate) fn review(sources: Vec<Bound>, thumbnails: bool) -> AppResult<Self> {
        Self::with_previews(
            sources,
            move |target| thumbnails && local_folder(target),
            recycle::occupied,
        )
    }

    pub(crate) fn is_local_folder(&self, id: usize) -> bool {
        self.sources.get(id).is_some_and(local_folder)
    }

    fn with_previews(
        sources: Vec<Bound>,
        previews: impl Fn(&Bound) -> bool + Send + 'static,
        occupancy: impl Fn() -> Option<bool> + Send + 'static,
    ) -> AppResult<Self> {
        let generation = Arc::new(AtomicU64::new(0));
        let current = generation.clone();
        let thumbnails = Arc::new(AtomicBool::new(true));
        let enabled = thumbnails.clone();
        let (tx, jobs) = mpsc::sync_channel::<(u64, Request)>(MAX_JOBS);
        let (send, rx) = mpsc::channel();
        let (started, init) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("shell-images".into())
            .spawn(move || {
                let apartment = Apartment::enter();
                let _ = started.send(apartment.as_ref().map(|_| ()).map_err(Clone::clone));
                let Ok(_com) = apartment else { return };
                let allow = |item: &Bound| enabled.load(Ordering::Acquire) && previews(item);
                for (epoch, request) in jobs {
                    if epoch != current.load(Ordering::Acquire) {
                        continue;
                    }
                    let result = match request {
                        Request::Image(key, target) => Reply::Image(decode(&target, key, |name| {
                            load(name, key, allow(&target))
                        })),
                        Request::Custom(key, target, full, art) => {
                            custom::load(key, &target, full, art, allow(&target))
                        }
                        Request::BinIcon(key, full) => {
                            Reply::BinIcon(recycle::icon(key, full), full)
                        }
                        Request::BinState => Reply::BinState(occupancy()),
                    };
                    if send.send((epoch, result)).is_err() {
                        break;
                    }
                }
                crate::check::sync_stage("image_jobs_closed");
                drop(_com);
                crate::check::sync_stage("image_apartment_left");
            })
            .map_err(|e| e.to_string())?;
        init.recv().map_err(|e| e.to_string())??;
        Ok(Self {
            fallback: fallback()?,
            custom: None,
            badges: true,
            sources,
            bin: None,
            generation,
            thumbnails,
            tx: Some(tx),
            worker: Some(worker),
            rx,
            pending: HashSet::new(),
            ready: HashMap::new(),
            bytes: 0,
            serial: 0,
            visible: HashSet::new(),
            queue_full: false,
            next_retry: None,
        })
    }

    // One STA per surface. Revision checks both before decoding and
    // before installation protect even a reused (row, size) cache key.
    fn cancel_requests(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.pending.clear();
        self.queue_full = false;
        self.next_retry = None;
    }

    // A fresh Shell read invalidates jobs, not the pixels currently on screen.
    // Keep the configured artwork, badges and every DPI variant until replaced.
    pub(crate) fn refresh(&mut self, thumbnails: Option<bool>) {
        if self.tx.is_none() {
            return;
        }
        self.cancel_requests();
        if let Some(enabled) = thumbnails {
            self.thumbnails.store(enabled, Ordering::Release);
        }
        if let Some(bin) = &mut self.bin {
            bin.rebind(&self.sources);
        }
        for cached in self.ready.values_mut() {
            cached.reload = Reload::Now;
        }
    }

    pub fn replace(&mut self, sources: Vec<Bound>, mapping: &[Option<usize>]) {
        self.cancel_requests();
        if let Some(bin) = &mut self.bin {
            bin.rebind(&sources);
        }
        self.visible.clear();
        self.bytes = 0;
        let mut old = std::mem::take(&mut self.ready);
        let mut remap = HashMap::new();
        for (id, prior) in mapping.iter().enumerate() {
            if let Some(prev) = *prior
                && sources[id].keeps_image_of(&self.sources[prev])
            {
                remap.insert(prev, id);
            }
        }
        if let Some(Ok(store)) = &mut self.custom {
            store.rebind_images(&sources, &mut remap);
        }
        for ((row, size), mut data) in old.drain() {
            if let Some(&id) = remap.get(&row) {
                data.value.key = (id, size);
                self.bytes += data.value.bytes();
                self.ready.insert(data.value.key, data);
            }
        }
        self.sources = sources;
    }

    fn request(&mut self, key: Key) {
        if let Some(entry) = self.ready.get(&key) {
            match entry.reload {
                Reload::Idle => return,
                Reload::Now => {}
                Reload::Retry { at, .. } => {
                    // A previously hidden or remapped row may be visible again.
                    if self.visible.contains(&key) && !self.pending.contains(&key) {
                        self.wake_at(at);
                    }
                    return;
                }
            }
        }
        self.enqueue(key);
    }

    // Bound all work ahead of the one STA, including decoded results that
    // have not been installed yet. A full queue never blocks window input.
    fn enqueue(&mut self, key: Key) {
        if self.pending.len() >= MAX_JOBS
            || self.pending.contains(&key)
            || (self.ready.len() + self.pending.len() >= MAX_IMAGES
                && !self.ready.contains_key(&key))
        {
            return;
        }
        if let Some(tx) = &self.tx {
            let generation = self.generation.load(Ordering::Relaxed);
            let is_bin = self.bin.as_ref().is_some_and(|bin| bin.row == Some(key.0));
            let full = if let Some(bin) = &mut self.bin
                && bin.row == Some(key.0)
            {
                // Do not race the first occupancy read with a cached namespace icon.
                if bin.pending || bin.retry {
                    bin.deferred = true;
                    return;
                }
                bin.occupied
            } else {
                None
            };
            let target = &self.sources[key.0];
            let request = if let Some(Ok(store)) = &self.custom
                && let Some(art) = store.artwork(key.0, target, full)
            {
                Request::Custom(key, target.clone(), full, art.clone())
            } else if is_bin {
                Request::BinIcon(key, full)
            } else {
                Request::Image(key, target.clone())
            };
            match tx.try_send((generation, request)) {
                Ok(()) => {
                    self.pending.insert(key);
                }
                // Superseded jobs can still be in the worker's queue even
                // after pending was cleared by a directory change.
                Err(TrySendError::Full(_)) => self.queue_full = true,
                Err(TrySendError::Disconnected(_)) => {}
            }
        }
    }

    pub(crate) fn prepare(&mut self, frames: &[crate::model::Frame]) {
        self.visible.clear();
        self.visible
            .extend(frames.iter().map(|f| (f.id, f.image_size)));
        if self.ready.len() + self.pending.len() >= MAX_IMAGES {
            self.reclaim();
        }
        // Refill even when the dirty rectangle does not intersect these
        // rows. Paint order must not starve images behind the first batch.
        for f in frames {
            self.request((f.id, f.image_size));
        }
    }

    fn reclaim(&mut self) {
        self.ready.retain(|key, entry| {
            if self.visible.contains(key) {
                true
            } else {
                self.bytes -= entry.value.bytes();
                false
            }
        });
    }

    pub(crate) fn serial(&self, id: usize, px: i32) -> u64 {
        self.ready.get(&(id, px)).map_or(0, |e| e.serial)
    }

    pub fn get(&mut self, id: usize, px: i32) -> &Image {
        self.request((id, px));
        self.peek(id, px)
    }

    pub(crate) fn peek(&self, id: usize, px: i32) -> &Image {
        self.ready
            .get(&(id, px))
            .and_then(|entry| entry.value.image.as_ref())
            .unwrap_or(&self.fallback)
    }

    pub(crate) fn set_badges(&mut self, visible: bool) {
        if self.badges == visible {
            return;
        }
        self.badges = visible;
        for entry in self.ready.values_mut() {
            if entry.value.toggle_badge() {
                self.serial += 1;
                entry.serial = self.serial;
            }
        }
    }

    fn wake_at(&mut self, at: Instant) {
        self.next_retry = Some(self.next_retry.map_or(at, |next| next.min(at)));
    }

    fn missing(&mut self, key: Key, now: Instant) -> Reload {
        if let Some(bin) = &mut self.bin
            && bin.row == Some(key.0)
        {
            bin.force = true;
            return Reload::Idle;
        }
        let step = match self.ready.get(&key) {
            Some(old) if old.value.image.is_some() => return Reload::Idle,
            Some(Cached {
                reload: Reload::Retry { step, .. },
                ..
            }) => step + 1,
            _ => 0,
        };
        const DELAYS: [Duration; 2] = [Duration::from_millis(300), Duration::from_secs(2)];
        let Some(delay) = DELAYS.get(step) else {
            return Reload::Idle;
        };
        let at = now + *delay;
        self.wake_at(at);
        Reload::Retry { at, step }
    }

    // The existing image timer can dispatch a retry directly, without a
    // paint. Deadlines belong to cached versions, not reusable row numbers.
    fn retry_visible(&mut self, now: Instant) {
        if self.next_retry.is_none_or(|at| at > now) || self.pending.len() >= MAX_JOBS {
            return;
        }
        let mut next = None;
        let mut due = Vec::new();
        for (&key, entry) in &self.ready {
            if let Reload::Retry { at, .. } = entry.reload
                && self.visible.contains(&key)
                && !self.pending.contains(&key)
            {
                if at <= now && due.len() < MAX_JOBS - self.pending.len() {
                    due.push(key);
                } else {
                    next = Some(next.map_or(at, |t: Instant| t.min(at)));
                }
            }
        }
        self.next_retry = next;
        for key in due {
            self.enqueue(key);
        }
    }

    pub fn poll(&mut self) -> bool {
        self.poll_at(Instant::now())
    }

    fn poll_at(&mut self, now: Instant) -> bool {
        let mut changed = std::mem::take(&mut self.queue_full);
        let saturated = self.pending.len() == MAX_JOBS;
        while let Ok((epoch, reply)) = self.rx.try_recv() {
            if epoch != self.generation.load(Ordering::Relaxed) {
                continue;
            }
            let mut entry = match reply {
                Reply::Image(entry) => entry,
                Reply::BinIcon(entry, full) => {
                    if self.bin.as_ref().is_none_or(|bin| bin.occupied != full) {
                        changed |= self.pending.remove(&entry.key);
                        continue;
                    }
                    entry
                }
                Reply::BinState(state) => {
                    changed |= self.update_bin(state);
                    continue;
                }
            };
            if !self.pending.remove(&entry.key) {
                continue;
            }
            let mut reload = Reload::Idle;
            if entry.image.is_none() {
                reload = self.missing(entry.key, now);
                if let Some(old) = self.ready.get_mut(&entry.key) {
                    old.reload = reload;
                    continue;
                }
            }
            let old_bytes = self
                .ready
                .get(&entry.key)
                .map_or(0, |old| old.value.bytes());
            if self.bytes - old_bytes + entry.bytes() > IMAGE_BYTES {
                self.reclaim();
            }
            if let Some(old) = self.ready.get_mut(&entry.key) {
                if self.bytes - old.value.bytes() + entry.bytes() > IMAGE_BYTES {
                    old.reload = Reload::Idle;
                    continue;
                }
                self.bytes -= old.value.bytes();
            }
            if self.bytes + entry.bytes() > IMAGE_BYTES {
                entry.image = None;
                entry.badge = Default::default();
                entry.kind = Kind::Fallback;
            } else if !self.badges {
                // Apply the current setting, not a stale value captured
                // when a request was queued on the image STA.
                entry.toggle_badge();
            }
            self.bytes += entry.bytes();
            self.serial += 1;
            self.ready.insert(
                entry.key,
                Cached {
                    value: entry,
                    serial: self.serial,
                    reload,
                },
            );
            changed = true;
        }
        self.poll_bin();
        self.retry_visible(now);
        // A whole refresh batch may fail without changing any pixel. In
        // that case prepare() still has to submit the next visible batch.
        changed || (saturated && self.pending.len() < MAX_JOBS)
    }

    // Split cancellation from the COM-aware wait. The window must release
    // the model borrow before waiting, and the STA must leave before the
    // owner HWND is destroyed (Shell can send synchronous window messages).
    pub fn stop(&mut self) -> Option<thread::JoinHandle<()>> {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.tx.take();
        self.worker.take()
    }

    pub fn kind(&self, id: usize, px: i32) -> Option<Kind> {
        self.ready.get(&(id, px)).map(|entry| entry.value.kind)
    }
}

pub fn finish_images(worker: thread::JoinHandle<()>) -> AppResult<()> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, System::Com::CoWaitForMultipleHandles};
    let handle = HANDLE(worker.as_raw_handle());
    unsafe { CoWaitForMultipleHandles(0, 3000, &[handle]) }.map_err(|_| "图像线程未及时退出")?;
    worker.join().map_err(|_| "图像线程异常退出".into())
}

impl Drop for Images {
    fn drop(&mut self) {
        if let Some(worker) = self.stop() {
            crate::window::record_teardown(finish_images(worker));
        }
    }
}

#[test]
fn a_late_thumbnail_cannot_clear_a_new_request_or_overwrite_new_pixels() {
    let (tx, jobs) = mpsc::sync_channel(MAX_JOBS);
    let (send, rx) = mpsc::channel();
    let pixel = |argb| Image {
        w: 1,
        h: 1,
        data: vec![argb],
    };
    let thumbnail = |argb| Loaded {
        key: (0, 72),
        image: Some(pixel(argb)),
        badge: Default::default(),
        kind: Kind::Thumbnail,
    };
    let mut cache = Images {
        fallback: pixel(0),
        custom: None,
        badges: true,
        sources: vec![Bound::item("old".into(), None)],
        bin: None,
        pending: HashSet::new(),
        ready: HashMap::new(),
        bytes: 0,
        serial: 0,
        visible: HashSet::new(),
        queue_full: false,
        next_retry: None,
        tx: Some(tx),
        rx,
        generation: Arc::new(AtomicU64::new(0)),
        thumbnails: Arc::new(AtomicBool::new(true)),
        worker: None,
    };
    cache.get(0, 72);
    let old = jobs.recv().unwrap().0;
    cache.replace(vec![Bound::item("new".into(), None)], &[None]);
    cache.get(0, 72);
    let new = jobs.recv().unwrap().0;
    assert_ne!(old, new);
    send.send((old, Reply::Image(thumbnail(0xFF0000)))).unwrap();
    assert!(!cache.poll());
    assert!(cache.pending.contains(&(0, 72)));
    send.send((new, Reply::Image(thumbnail(0xFF)))).unwrap();
    send.send((old, Reply::Image(thumbnail(0xFF0000)))).unwrap();
    assert!(cache.poll());
    assert_eq!(cache.get(0, 72).data[0], 0xFF);
}

#[cfg(test)]
mod pressure;

#[test]
fn simulated_cloud_and_reparse_entries_do_not_start_the_image_provider() {
    use windows::Win32::Storage::FileSystem::*;
    let dir = crate::fixture::fresh_dir("image-policy").unwrap();
    let path = dir.join("sample.png");
    std::fs::write(&path, b"isolated").unwrap();
    let local = Bound::capture(&path).unwrap();
    let mut reads = 0;
    let key = (0, 72);
    let mut provider = |name: &OsString| {
        reads += 1;
        assert_eq!(std::fs::read(name).unwrap(), b"isolated");
        Loaded {
            key,
            image: None,
            badge: Default::default(),
            kind: Kind::Icon,
        }
    };
    for flag in [
        FILE_ATTRIBUTE_RECALL_ON_OPEN,
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_REPARSE_POINT,
    ] {
        let cloud = local.clone().with_attributes(flag);
        assert_eq!(decode(&cloud, key, &mut provider).kind, Kind::Fallback);
    }
    assert_eq!(decode(&local, key, &mut provider).kind, Kind::Icon);
    assert_eq!(reads, 1);
}
