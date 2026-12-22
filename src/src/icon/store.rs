//! Windows host for saved artwork. Ordinary display decodes on the worker;
//! archive imports validate all pixels before publishing.
use super::*;
use crate::{
    snapshot::{self, Stamp},
    storage::{FixedFile, Slot},
};
use artwork::INVALID;
use std::{
    io::Cursor,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
};

const BYTES: usize = (SIDE * SIDE * 4) as usize;
const IO: &str = "无法读写自定义图标，未应用更改";
pub(super) const CONFLICT: &str = "图标已在其他窗口更改，请重新启动后再试";

const FILE: FixedFile = FixedFile {
    slot: Slot::Icons,
    limit: artwork::LIMIT as u64,
    io: IO,
    invalid: IO,
    conflict: CONFLICT,
};

pub(super) type Entries = artwork::Entries<Artwork>;

pub(crate) struct Store {
    root: PathBuf,
    pub(super) version: Option<Stamp>,
    pub(super) entries: Entries,
    pub(super) bound: artwork::Bindings,
}

// Worker and store share the immutable PNG, never the decoded frame. Only
// successful pixel checks are remembered; loading icons.bin isn't one.
#[derive(Clone)]
pub(crate) struct Artwork(Arc<Payload>);

struct Payload {
    png: Box<[u8]>,
    checked: AtomicBool,
}

impl From<&[u8]> for Artwork {
    fn from(bytes: &[u8]) -> Self {
        Self::new(bytes.into(), false)
    }
}

impl AsRef<[u8]> for Artwork {
    fn as_ref(&self) -> &[u8] {
        &self.0.png
    }
}

impl Artwork {
    fn new(png: Box<[u8]>, checked: bool) -> Self {
        Self(Arc::new(Payload {
            png,
            checked: AtomicBool::new(checked),
        }))
    }

    fn checked(&self) -> bool {
        self.0.checked.load(Relaxed)
    }

    fn premultiplied(bytes: &[u8]) -> bool {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .all(|[b, g, r, a]| b <= a && g <= a && r <= a)
    }

    // The internal PNG is private to IconLayer. Encode the four already
    // premultiplied channels verbatim, avoiding repeated unpremultiply loss.
    pub(super) fn encode(image: Image) -> AppResult<Self> {
        if image.w != SIDE || image.h != SIDE || image.data.len() != BYTES / 4 {
            return Err(INVALID.into());
        }
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, SIDE as u32, SIDE as u32);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().map_err(|_| IO)?;
        let pixels: Vec<_> = image.data.into_iter().flat_map(u32::to_le_bytes).collect();
        if !Self::premultiplied(&pixels) {
            return Err(INVALID.into());
        }
        writer.write_image_data(&pixels).map_err(|_| IO)?;
        writer.finish().map_err(|_| IO)?;
        Ok(Self::new(data.into(), true))
    }

    fn pixels(payload: &[u8], bytes: &mut [u8]) -> AppResult<()> {
        #[cfg(test)]
        DECODES.set(DECODES.get() + 1);
        let mut decoder = png::Decoder::new(Cursor::new(payload));
        decoder.set_limits(png::Limits { bytes: 2 << 20 });
        let mut reader = decoder.read_info().map_err(|_| INVALID)?;
        let info = reader.info();
        if (info.width, info.height) != (SIDE as u32, SIDE as u32)
            || info.color_type != png::ColorType::Rgba
            || info.bit_depth != png::BitDepth::Eight
            || info.animation_control.is_some()
        {
            return Err(INVALID.into());
        }
        let frame = reader.next_frame(bytes).map_err(|_| INVALID)?;
        if frame.buffer_size() != BYTES || !Self::premultiplied(bytes) {
            return Err(INVALID.into());
        }
        reader.finish().map_err(|_| INVALID.into())
    }

    pub(super) fn image(&self) -> AppResult<Image> {
        let mut bytes = vec![0; BYTES];
        Self::pixels(self.as_ref(), &mut bytes)?;
        self.0.checked.store(true, Relaxed);
        let data = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .collect();
        Ok(Image {
            w: SIDE,
            h: SIDE,
            data,
        })
    }
}

#[cfg(test)]
thread_local! {
    static DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn v1_png_still_opens() -> AppResult<()> {
    let art = Artwork::encode(Image {
        w: SIDE,
        h: SIDE,
        data: vec![0xff112233; BYTES / 4],
    })?;
    let key = ObjectKey {
        identity: vec![1; 32],
        leaf: vec![65, 0],
    };
    let entries = Entries::from([(key.clone(), Some(art))]);
    let mut old = artwork::encode(&entries)?;
    const V1: &[u8] = b"IconLayer icons 1\n";
    old[..V1.len()].copy_from_slice(V1);
    let end = old.len() - 4;
    let crc = crc32fast::hash(&old[..end]);
    old[end..].copy_from_slice(&crc.to_le_bytes());
    assert_eq!(
        artwork::decode::<Artwork>(&old)?[&key]
            .as_ref()
            .unwrap()
            .image()?
            .data[0],
        0xff112233
    );

    Ok(())
}

impl Pending {
    pub(super) fn full(&self) -> bool {
        artwork::full(&self.next)
    }
}

// Mirror Bound::layout_item's two tagged stamps. Missing files must remain
// restorable, so verify the wire identity without looking up a live path.
fn valid_key(saved: &ObjectKey) -> bool {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    fn after_stamp(bytes: &[u8]) -> Option<&[u8]> {
        bytes.get(match bytes.first()? {
            1 => 33.., // tag, u64 volume, 128-bit id, creation time
            2 => 21.., // tag, three u32s, creation time
            _ => return None,
        })
    }
    let wide = |bytes: &[u8]| {
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>()
    };
    if let Some(pair) = saved.identity.strip_prefix(b"entry:") {
        let name = wide(&saved.leaf);
        return after_stamp(pair).and_then(after_stamp) == Some(&[][..])
            && saved.leaf.len().is_multiple_of(2)
            && !name.is_empty()
            && name != [46]
            && name != [46, 46]
            && !name.iter().any(|c| matches!(c, 0 | 47 | 58 | 92));
    }
    let Some(raw) = saved.identity.strip_prefix(b"namespace:") else {
        return false;
    };
    // Only the recycle bin has a one-byte occupancy suffix.
    let full = (!raw.len().is_multiple_of(2)).then(|| raw.last() == Some(&1));
    let name = wide(raw);
    if !name.starts_with(&[58, 58]) || name.len() == 2 || name.contains(&0) {
        return false;
    }
    let item = Bound::item(OsString::from_wide(&name), None);
    key(&item, full).as_ref() == Some(saved)
}

fn count_images<T>(entries: &artwork::Entries<T>) -> AppResult<usize> {
    let mut count = 0;
    for (key, art) in entries {
        if !valid_key(key) {
            return Err(INVALID.into());
        }
        count += usize::from(art.is_some());
    }
    Ok(count)
}

// Only borrowed PNGs cross the thread boundary. No HWND, COM, file or
// desktop access. At most four 256 KiB frame buffers, including the caller.
fn check_pixels(pngs: &[&[u8]]) -> AppResult<()> {
    if pngs.is_empty() {
        return Ok(());
    }
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let run = || {
        let mut scratch = vec![0; BYTES];
        while !failed.load(Relaxed) {
            let Some(png) = pngs.get(next.fetch_add(1, Relaxed)) else {
                break;
            };
            if Artwork::pixels(png, &mut scratch).is_err() {
                failed.store(true, Relaxed);
            }
        }
    };
    if pngs.len() < 16 {
        run();
    } else {
        let lanes = thread::available_parallelism().map_or(1, |n| n.get().min(4));
        thread::scope(|scope| {
            for _ in 1..lanes {
                let worker = thread::Builder::new().name("archive-png".into());
                if worker
                    .spawn_scoped(scope, || {
                        crate::session::isolate();
                        run();
                    })
                    .is_err()
                {
                    break; // The caller drains all remaining work.
                }
            }
            run();
        });
    }
    if failed.load(Relaxed) {
        return Err(INVALID.into());
    }
    Ok(())
}

// Exact byte equality, not a checksum, authorizes reuse. New payloads stay
// borrowed through the backup write; publication allocates once per new PNG.
type Unique<'a> = HashMap<&'a [u8], Option<Artwork>>;

pub(crate) struct CheckedIcons<'a> {
    bytes: &'a [u8],
    entries: artwork::Entries<&'a [u8]>,
    unique: Unique<'a>,
    count: usize,
}

impl CheckedIcons<'_> {
    pub(crate) fn count(&self) -> usize {
        self.count
    }
}

impl Store {
    fn check_unique<'a>(&self, pngs: impl Iterator<Item = &'a [u8]>) -> AppResult<Unique<'a>> {
        let mut unique = Unique::new();
        for png in pngs {
            unique.entry(png).or_default();
        }
        if unique.is_empty() {
            return Ok(unique);
        }
        let local = self.entries.values().flatten();
        for art in local.clone() {
            if let Some(slot) = unique.get_mut(art.as_ref())
                && (slot.is_none() || art.checked())
            {
                *slot = Some(art.clone());
            }
        }
        let pending: Vec<_> = unique
            .iter()
            .filter_map(|(&png, cached)| {
                (!cached.as_ref().is_some_and(Artwork::checked)).then_some(png)
            })
            .collect();
        check_pixels(&pending)?;
        // The automatic backup can now skip even a just-opened icons.bin
        // when its PNGs matched the incoming archive.
        for art in local {
            if !art.checked() && unique.contains_key(art.as_ref()) {
                art.0.checked.store(true, Relaxed);
            }
        }
        Ok(unique)
    }

    pub(crate) fn archive(&self) -> AppResult<(Vec<u8>, usize)> {
        let count = count_images(&self.entries)?;
        self.check_unique(
            self.entries
                .values()
                .flatten()
                .filter(|art| !art.checked())
                .map(AsRef::as_ref),
        )?;
        Ok((artwork::encode(&self.entries)?, count))
    }

    pub(crate) fn validate_archive<'a>(&self, bytes: &'a [u8]) -> AppResult<CheckedIcons<'a>> {
        let entries = artwork::decode::<&[u8]>(bytes)?;
        let count = count_images(&entries)?;
        let unique = self.check_unique(entries.values().flatten().copied())?;
        Ok(CheckedIcons {
            bytes,
            entries,
            unique,
            count,
        })
    }

    pub(crate) fn restore_archive(
        &mut self,
        checked: CheckedIcons<'_>,
        sources: &[Bound],
    ) -> AppResult<HashSet<usize>> {
        let CheckedIcons {
            bytes,
            entries,
            mut unique,
            ..
        } = checked;
        let bound = artwork::Bindings::new(&entries, keys(sources));
        let affected = (0..sources.len())
            .filter(|&id| {
                self.bound.key(id).is_some()
                    || bound.key(id).is_some()
                    || recycle::is_bin(&sources[id])
            })
            .collect();
        // Publish the exact checked bytes. Only changed PNGs need new worker-owned storage.
        let version =
            FILE.replace_stamped(&self.root, bytes, self.version, || Ok(()), || Ok(()))?;
        self.entries = entries
            .into_iter()
            .map(|(key, payload)| {
                let art = payload.map(|png| {
                    unique
                        .get_mut(png)
                        .expect("checked PNG")
                        .get_or_insert_with(|| Artwork::new(png.into(), true))
                        .clone()
                });
                (key, art)
            })
            .collect();
        self.version = Some(version);
        self.bound = bound;
        Ok(affected)
    }

    pub(crate) fn open(root: PathBuf) -> AppResult<Self> {
        let (version, entries) = match FILE.load_stamped(&root, |bytes| artwork::decode(bytes))? {
            Some((version, entries)) => (Some(version), entries),
            None => (None, Entries::new()),
        };
        Ok(Self {
            root,
            version,
            entries,
            bound: artwork::Bindings::default(),
        })
    }

    pub(super) fn save(
        &mut self,
        entries: &Entries,
        item: &Bound,
        cleanup: Option<&Confirmed>,
    ) -> crate::failure::HostResult<()> {
        let bytes = artwork::encode(entries)?;
        let next = FILE.replace_stamped(
            &self.root,
            &bytes,
            self.version,
            || {
                // The modal owner already validated the parent. Recheck the
                // leaf without pumping Known-Folder COM under a model borrow.
                if !snapshot::current(&item.source, item.version) {
                    return Err(crate::failure::HostError::StaleItem(
                        "项目已改变，请重新选择",
                    ));
                }
                Ok(())
            },
            || {
                if let Some(cleanup) = cleanup {
                    cleanup.validate()?;
                }
                Ok(())
            },
        )?;
        self.version = Some(next);
        Ok(())
    }
}

#[cfg(test)]
mod archive_tests {
    use super::*;
    use crate::shell::Images;

    fn sample(color: u32) -> Change {
        Change::Replace(Image {
            w: SIDE,
            h: SIDE,
            data: vec![color; BYTES / 4],
        })
    }

    #[test]
    fn icon_archive_restores_pixels_defaults_and_cache() -> AppResult<()> {
        crate::session::isolate();
        let root = crate::fixture::fresh_dir("icon-archive")?;
        let a = root.join("a");
        let b = root.join("b");
        std::fs::write(&a, b"sample").unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        let dir = Bound::directory(&root)?;
        let rows = vec![dir.child(&a)?, dir.child(&b)?];
        let mut images = Images::stock()?;
        images.replace(rows.clone(), &[None, None]);
        images.use_custom_icons(Ok(root.clone()));
        let empty = images.archive_icons()?.0;
        images.edit_icon(0, None, sample(0xff123456))?;
        let (bytes, count) = images.archive_icons()?;
        assert_eq!(count, 1);
        assert_eq!(artwork::decode::<&[u8]>(&bytes)?.len(), 2);
        let checked = images.validate_icon_archive(&bytes)?;
        assert_eq!(checked.count(), count);
        images.edit_icon(0, None, sample(0xff234567))?;
        images.edit_icon(1, None, sample(0xff345678))?;
        images.settle_fixture(0, SIDE)?;
        images.restore_icons(checked)?;
        images.settle_fixture(0, SIDE)?;
        assert_eq!(images.get(0, SIDE).data[0], 0xff123456);
        assert!(images.preview_icon(1)?.1.is_none());
        assert_eq!(Store::open(root.clone())?.archive()?.0, bytes);
        images.restore_icons(images.validate_icon_archive(&empty)?)?;
        assert!(images.preview_icon(0)?.1.is_none());
        assert!(Store::open(root)?.entries.is_empty());
        Ok(())
    }

    #[test]
    fn icon_archive_rejects_bad_identity_png_and_stale_writer() -> AppResult<()> {
        crate::session::isolate();
        let root = crate::fixture::fresh_dir("icon-archive-stale")?;
        let rows = [Bound::item(
            "::{645FF040-5081-101B-9F08-00AA002F954E}".into(),
            None,
        )];
        let mut store = Store::open(root.clone())?;
        let empty = store.archive()?.0;
        store.commit(0, &rows, Some(true), sample(0xff123456))?;
        let valid = store.archive()?.0;
        let (key, art) = store.entries.first_key_value().unwrap();
        let mut bad = key.clone();
        *bad.identity.last_mut().unwrap() = 2;
        let invalid = artwork::encode(&Entries::from([(bad, art.clone())]))?;
        let corrupt = artwork::encode(&Entries::from([(
            key.clone(),
            Some(Artwork::from(&b"broken"[..])),
        )]))?;
        for bytes in [invalid, corrupt] {
            assert!(store.validate_archive(&bytes).is_err());
        }
        assert_eq!(store.archive()?.0, valid);
        let mut other = Store::open(root.clone())?;
        other.commit(0, &rows, Some(false), sample(0xff234567))?;
        let checked = store.validate_archive(&empty)?;
        assert!(store.restore_archive(checked, &rows).is_err());
        assert_eq!(Store::open(root)?.archive()?, other.archive()?);
        assert_eq!(store.archive()?.0, valid);
        Ok(())
    }

    #[test]
    fn icon_archive_checks_one_shared_png_once_across_load_backup_and_publish() -> AppResult<()> {
        crate::session::isolate();
        let root = crate::fixture::fresh_dir("icon-archive-shared")?;
        let file = root.join("item");
        std::fs::write(&file, b"sample").unwrap();
        let item = Bound::directory(&root)?.child(&file)?;
        crate::icon::fill_fixture(&root, &item, 8192)?;
        let mut store = Store::open(root)?;
        let bytes = artwork::encode(&store.entries)?;
        // A single distinct payload takes the synchronous path, so a
        // thread-local counter cannot include work from concurrent tests.
        DECODES.set(0);
        let checked = store.validate_archive(&bytes)?;
        assert_eq!(checked.count(), 8192);
        assert_eq!(DECODES.get(), 1);
        assert_eq!(store.archive()?.0, bytes);
        store.restore_archive(checked, &[item])?;
        assert_eq!(store.validate_archive(&bytes)?.count(), 8192);
        assert_eq!(DECODES.get(), 1);
        let mut images = store.entries.values().flatten();
        let first = images.next().unwrap();
        assert!(images.all(|other| Arc::ptr_eq(&first.0, &other.0)));
        Ok(())
    }

    #[test]
    fn icon_archive_batch_rejects_a_single_corrupt_image() -> AppResult<()> {
        crate::session::isolate();
        let root = crate::fixture::fresh_dir("icon-archive-batch")?;
        let store = Store::open(root)?;
        let mut entries = Entries::new();
        for i in 0..32 {
            let item = Bound::item(format!("::test{i}").into(), None);
            let Change::Replace(image) = sample(0xff000000 | i) else {
                unreachable!()
            };
            entries.insert(key(&item, None).unwrap(), Some(Artwork::encode(image)?));
        }
        let bytes = artwork::encode(&entries)?;
        assert_eq!(store.validate_archive(&bytes)?.count(), 32);
        let last = entries.values_mut().last().unwrap();
        let payload = last.as_ref().unwrap().as_ref();
        *last = Some(Artwork::from(&payload[..payload.len() - 8]));
        let invalid = artwork::encode(&entries)?;
        assert!(store.validate_archive(&invalid).is_err());
        Ok(())
    }
}
