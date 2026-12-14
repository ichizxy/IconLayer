//! A versioned, bounded collection of opaque object keys and lossless pixels.
//! Open once at startup; only a confirmed edit replaces the collection.
use super::*;
use crate::snapshot::Stamp;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Cursor, ErrorKind, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT,
};

const NAME: &str = "icons.bin";
const MAGIC: &[u8] = b"IconLayer icons 2\n";
const V1: &[u8] = b"IconLayer icons 1\n";
const LIMIT: usize = 64 << 20;
const IMAGE_LIMIT: usize = 512 << 10;
const BYTES: usize = (SIDE * SIDE * 4) as usize;
const INVALID: &str = "自定义图标数据损坏或版本不兼容，未覆盖原文件";
const IO: &str = "无法读写自定义图标，未应用更改";
pub(super) const CONFLICT: &str = "图标已在其他窗口更改，请重新启动后再试";
const CAPACITY: &str = "自定义图标已达到容量上限";

// Empty v2 payloads reserve the names of unmodified hard links. They are
// identity evidence only; they never represent an image or a restore action.
pub(super) type Entries = BTreeMap<ObjectKey, Option<Artwork>>;

pub(crate) struct Store {
    root: PathBuf,
    pub(super) version: Option<Stamp>,
    pub(super) entries: Entries,
    pub(super) bound: HashMap<usize, ObjectKey>,
}

impl Artwork {
    // The internal PNG payload is never exported. Encode the four already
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
        writer.write_image_data(&pixels).map_err(|_| IO)?;
        writer.finish().map_err(|_| IO)?;
        Ok(Self(data.into()))
    }

    pub(super) fn image(&self) -> AppResult<Image> {
        let mut decoder = png::Decoder::new(Cursor::new(&*self.0));
        decoder.set_limits(png::Limits { bytes: 2 << 20 });
        let mut reader = decoder.read_info().map_err(|_| INVALID)?;
        let info = reader.info();
        if (info.width, info.height) != (SIDE as u32, SIDE as u32)
            || info.color_type != png::ColorType::Rgba
            || info.bit_depth != png::BitDepth::Eight
        {
            return Err(INVALID.into());
        }
        let mut bytes = vec![0; BYTES];
        let frame = reader.next_frame(&mut bytes).map_err(|_| INVALID)?;
        if frame.buffer_size() != BYTES
            || bytes
                .as_chunks::<4>()
                .0
                .iter()
                .any(|[b, g, r, a]| b > a || g > a || r > a)
        {
            return Err(INVALID.into());
        }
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

fn field<'a>(bytes: &mut &'a [u8], limit: usize) -> AppResult<&'a [u8]> {
    let (length, rest) = bytes.split_first_chunk::<4>().ok_or(INVALID)?;
    *bytes = rest;
    let n = u32::from_le_bytes(*length) as usize;
    if n > limit {
        return Err(INVALID.into());
    }
    bytes.split_off(..n).ok_or_else(|| INVALID.into())
}

fn decode(bytes: &[u8]) -> AppResult<Entries> {
    let (body, crc) = bytes.split_last_chunk::<4>().ok_or(INVALID)?;
    if crc32fast::hash(body) != u32::from_le_bytes(*crc) {
        return Err(INVALID.into());
    }
    let legacy = body.starts_with(V1);
    let mut rest = body
        .strip_prefix(if legacy { V1 } else { MAGIC })
        .ok_or(INVALID)?;
    let mut entries = Entries::new();
    while !rest.is_empty() {
        let key = ObjectKey {
            identity: field(&mut rest, 4096)?.to_vec(),
            leaf: field(&mut rest, 1024)?.to_vec(),
        };
        let pixels = field(&mut rest, IMAGE_LIMIT)?;
        let art = (!pixels.is_empty()).then(|| Artwork(pixels.into()));
        if key.identity.is_empty()
            || (art.is_none() && (legacy || key.leaf.is_empty()))
            || entries.len() >= 8192
            || entries.insert(key, art).is_some()
        {
            return Err(INVALID.into());
        }
    }
    Ok(entries)
}

fn full(entries: &Entries) -> bool {
    // Three length-prefixed fields per record, plus the header and final CRC.
    entries.len() > 8192
        || entries.iter().fold(MAGIC.len() + 4, |bytes, (key, art)| {
            bytes + 12 + key.identity.len() + key.leaf.len() + art.as_ref().map_or(0, |a| a.0.len())
        }) > LIMIT
}

#[test]
fn byte_limit_counts_lengths_and_crc_and_v1_still_opens() -> AppResult<()> {
    let art = Artwork::encode(Image {
        w: SIDE,
        h: SIDE,
        data: vec![0xff112233; BYTES / 4],
    })?;
    let key = ObjectKey {
        identity: vec![1; 32],
        leaf: vec![65, 0],
    };
    let mut entries = Entries::from([(key.clone(), Some(art))]);
    let mut old = encode(&entries)?;
    old[..V1.len()].copy_from_slice(V1);
    let end = old.len() - 4;
    let crc = crc32fast::hash(&old[..end]);
    old[end..].copy_from_slice(&crc.to_le_bytes());
    assert_eq!(
        decode(&old)?[&key].as_ref().unwrap().image()?.data[0],
        0xff112233
    );

    let block = Artwork(vec![1; IMAGE_LIMIT].into());
    entries.clear();
    for i in 0..127 {
        entries.insert(
            ObjectKey {
                identity: vec![i],
                leaf: vec![],
            },
            Some(block.clone()),
        );
    }
    let remaining = LIMIT - MAGIC.len() - 4 - 127 * IMAGE_LIMIT - 128 * 13;
    let last = ObjectKey {
        identity: vec![127],
        leaf: vec![],
    };
    entries.insert(last.clone(), Some(Artwork(vec![1; remaining].into())));
    assert!(!full(&entries));
    entries.insert(last, Some(Artwork(vec![1; remaining + 1].into())));
    assert_eq!(encode(&entries).unwrap_err(), CAPACITY);
    Ok(())
}

impl Pending {
    pub(super) fn full(&self) -> bool {
        full(&self.next)
    }
}

fn encode(entries: &Entries) -> AppResult<Vec<u8>> {
    if full(entries) {
        return Err(CAPACITY.into());
    }
    let mut bytes = MAGIC.to_vec();
    for (key, art) in entries {
        for (field, limit) in [
            (&key.identity[..], 4096),
            (&key.leaf, 1024),
            (art.as_ref().map_or(&[][..], |art| &art.0), IMAGE_LIMIT),
        ] {
            if field.len() > limit {
                return Err(CAPACITY.into());
            }
            bytes.extend((field.len() as u32).to_le_bytes());
            bytes.extend(field);
        }
    }
    bytes.extend(crc32fast::hash(&bytes).to_le_bytes());
    Ok(bytes)
}

fn pin(path: &Path) -> AppResult<File> {
    Bound::directory(path)
        .and_then(|dir| dir.lock_directory())
        .map_err(|_| IO.into())
}

fn version(path: &Path) -> AppResult<Option<Stamp>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Ok(m)
            if m.is_file()
                && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
                && m.len() <= LIMIT as u64 =>
        {
            crate::snapshot::stamp(path.as_os_str())
                .filter(Stamp::local)
                .map(Some)
                .ok_or_else(|| IO.into())
        }
        _ => Err(IO.into()),
    }
}

impl Store {
    pub(crate) fn open(root: PathBuf) -> AppResult<Self> {
        let _root = pin(&root)?;
        let dir = root.join("IconLayer");
        let mut store = Store {
            root,
            version: None,
            entries: Entries::new(),
            bound: HashMap::new(),
        };
        if !dir.try_exists().map_err(|_| IO)? {
            return Ok(store);
        }
        let _dir = pin(&dir)?;
        let path = dir.join(NAME);
        store.version = version(&path)?;
        if store.version.is_some() {
            let mut bytes = Vec::new();
            File::options()
                .read(true)
                .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).0)
                .open(&path)
                .map_err(|_| IO)?
                .take((LIMIT + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|_| IO)?;
            if bytes.len() > LIMIT || version(&path)? != store.version {
                return Err(CONFLICT.into());
            }
            store.entries = decode(&bytes)?;
        }
        Ok(store)
    }

    pub(super) fn save(
        &mut self,
        entries: &Entries,
        item: &Bound,
        cleanup: Option<&Confirmed>,
    ) -> AppResult<()> {
        let bytes = encode(entries)?;
        let _root = pin(&self.root)?;
        let dir = self.root.join("IconLayer");
        if let Err(e) = fs::create_dir(&dir)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(IO.into());
        }
        let _dir = pin(&dir)?;
        let path = dir.join(NAME);
        let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|_| IO)?;
        let stage = dir.join(format!("icons-{guid:?}.tmp"));
        let mut file = File::create_new(&stage).map_err(|_| IO)?;
        let result = (|| -> AppResult<()> {
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| IO)?;
            drop(file);
            let next = version(&stage)?.ok_or(IO)?;
            // The modal owner already validated the parent. Recheck the
            // leaf here without pumping Known-Folder COM under a model borrow.
            if !crate::snapshot::current(&item.source, item.version) {
                return Err("项目已改变，请重新选择".into());
            }
            // Serialize the compare-and-replace across windows. No persistent
            // lock file and no removal of a pre-existing file on failure.
            let _writer = File::options()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
                .open(dir.join("icons.lock"))
                .map_err(|e| {
                    if e.kind() == ErrorKind::AlreadyExists {
                        CONFLICT
                    } else {
                        IO
                    }
                })?;
            if version(&path)? != self.version {
                return Err(CONFLICT.into());
            }
            if let Some(cleanup) = cleanup {
                cleanup.validate()?;
            }
            fs::rename(&stage, &path).map_err(|_| IO)?;
            self.version = Some(next);
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(stage);
        }
        result
    }
}
