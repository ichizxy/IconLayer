//! Keep the bin's namespace identity, but select artwork by occupancy on
//! the image STA. Never enumerate its contents or infer state from a label.
use super::*;
use std::{
    os::windows::ffi::OsStringExt,
    sync::LazyLock,
    time::{Duration, Instant},
};
use windows::{Win32::Storage::FileSystem::GetDriveTypeW, core::PWSTR};

static PARSING: LazyLock<OsString> = LazyLock::new(|| format!("::{{{CLSID_RecycleBin:?}}}").into());
const REVIEW_OCCUPANCY_INTERVAL: Duration = Duration::from_millis(2500);

pub(crate) fn is_bin(item: &Bound) -> bool {
    item.version.is_none() && item.source.eq_ignore_ascii_case(&*PARSING) && item.valid()
}

pub(crate) fn occupied() -> Option<bool> {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.ok()?;
    (info.i64NumItems >= 0).then_some(info.i64NumItems != 0)
}

// Ask Shell for the requested physical size, not a stretched 32 px system icon.
fn extract(path: PCWSTR, index: i32, px: i32) -> Option<Image> {
    let mut dib = Dib::new(px, px).ok()?;
    dib.pixels().fill(0);
    let mut icon = HICON::default();
    unsafe {
        SHDefExtractIconW(path, index, 0, Some(&mut icon), None, px as u32)
            .ok()
            .ok()?;
        if icon.is_invalid() {
            return None;
        }
        let result = DrawIconEx(dib.dc, 0, 0, icon, px, px, 0, None, DI_NORMAL);
        let _ = DestroyIcon(icon);
        result.ok()?;
    }
    dib.pixels()
        .iter()
        .any(|p| p >> 24 != 0)
        .then(|| dib.image())
}

fn configured(root: HKEY, full: bool, px: i32) -> Option<Image> {
    let prefix = if root == HKEY_CURRENT_USER {
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\"
    } else {
        ""
    };
    let key = HSTRING::from(format!(
        r"{prefix}CLSID\{{{CLSID_RecycleBin:?}}}\DefaultIcon"
    ));
    let mut text = [0u16; 2048];
    let mut bytes = size_of_val(&text) as u32;
    // RegGetValue expands REG_EXPAND_SZ; PathParseIconLocation handles quotes
    // and signed resource IDs as in "%SystemRoot%\System32\imageres.dll",-55.
    unsafe {
        RegGetValueW(
            root,
            &key,
            if full { w!("full") } else { w!("empty") },
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    }
    .ok()
    .ok()?;
    let index = unsafe { PathParseIconLocationW(PWSTR(text.as_mut_ptr())) };
    // No relative DLL search, network resource or cloud recall in a review.
    let path = OsString::from_wide(text.split(|&u| u == 0).next()?);
    let drive = [text[0], text[1], text[2], 0];
    if text[1] != b':' as u16
        || text[2] != b'\\' as u16
        || unsafe { GetDriveTypeW(PCWSTR(drive.as_ptr())) } != 3 // DRIVE_FIXED
        || !snapshot::stamp(&path).is_some_and(|v| v.local() && !v.is_directory())
    {
        return None;
    }
    extract(PCWSTR(text.as_ptr()), index, px)
}

fn stock(full: bool, px: i32) -> Option<Image> {
    let id = if full {
        SIID_RECYCLERFULL
    } else {
        SIID_RECYCLER
    };
    let mut info = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHGetStockIconInfo(id, SHGSI_ICONLOCATION, &mut info) }.ok()?;
    extract(PCWSTR(info.szPath.as_ptr()), info.iIcon, px)
}

pub(super) fn icon(key: Key, full: Option<bool>) -> Loaded {
    let Some(full) = full else {
        // Only before the first successful query. Never guess "empty".
        return load(&PARSING, key, false);
    };
    let image = configured(HKEY_CURRENT_USER, full, key.1)
        .or_else(|| configured(HKEY_CLASSES_ROOT, full, key.1))
        .or_else(|| stock(full, key.1));
    Loaded {
        key,
        badge: Default::default(),
        kind: if image.is_some() {
            Kind::Icon
        } else {
            Kind::Fallback
        },
        image,
    }
}

#[derive(Default)]
pub(super) struct Watch {
    pub(super) row: Option<usize>,
    pub(super) pending: bool,
    pub(super) retry: bool,
    pub(super) deferred: bool,
    pub(super) occupied: Option<bool>,
    pub(super) force: bool,
    next: Option<Instant>,
}

impl Watch {
    pub(super) fn rebind(&mut self, sources: &[Bound]) {
        self.pending = false;
        self.deferred = false;
        self.row = sources.iter().position(is_bin);
        if self.row.is_none() {
            *self = Self::default();
        }
    }
}

impl Images {
    pub(crate) fn watch_bin(&mut self, review: bool) {
        let mut watch = Watch::default();
        watch.rebind(&self.sources);
        // A review never rescans the directory. Its existing image timer
        // may refresh this one value without changing the frozen listing.
        if review && watch.row.is_some() {
            watch.next = Some(Instant::now());
        }
        self.bin = Some(watch);
        self.rescan_bin(false);
    }

    pub(super) fn poll_bin(&mut self) {
        if self.bin.as_ref().is_some_and(|watch| {
            !watch.pending && (watch.retry || watch.next.is_some_and(|t| Instant::now() >= t))
        }) {
            self.rescan_bin(false);
        }
    }

    pub(crate) fn rescan_bin(&mut self, force: bool) {
        let (Some(watch), Some(tx)) = (&mut self.bin, &self.tx) else {
            return;
        };
        if watch.row.is_none() {
            return;
        }
        watch.force |= force;
        if watch.pending {
            // F5 after a queued sample needs a sample taken after the key.
            watch.retry |= force;
            return;
        }
        let epoch = self.generation.load(Ordering::Relaxed);
        match tx.try_send((epoch, Request::BinState)) {
            Ok(()) => {
                watch.pending = true;
                watch.retry = false;
                if let Some(next) = &mut watch.next {
                    *next = Instant::now() + REVIEW_OCCUPANCY_INTERVAL;
                }
            }
            Err(TrySendError::Full(_)) => watch.retry = true,
            Err(TrySendError::Disconnected(_)) => self.disconnected(Instant::now()),
        }
    }

    pub(super) fn update_bin(&mut self, state: Option<bool>) -> bool {
        let Some(watch) = &mut self.bin else {
            return false;
        };
        if !std::mem::take(&mut watch.pending) || watch.retry {
            return false;
        }
        let mut changed = std::mem::take(&mut watch.deferred);
        let full = state.or(watch.occupied);
        if std::mem::take(&mut watch.force) || full != watch.occupied {
            watch.occupied = full;
            for (&(id, _), entry) in &mut self.ready {
                if Some(id) == watch.row {
                    entry.reload = Reload::Now;
                    changed = true;
                }
            }
        }
        if state.is_some() {
            self.accepted_read();
        }
        changed
    }
}

#[cfg(test)]
mod tests;
