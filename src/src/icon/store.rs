//! Windows host for saved artwork. PNG decoding stays on the image worker;
//! only a confirmed edit replaces the collection.
use super::*;
use crate::{
    snapshot::{self, Stamp},
    storage::{FixedFile, Slot},
};
use artwork::INVALID;
use std::{io::Cursor, path::PathBuf};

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

impl From<&[u8]> for Artwork {
    fn from(bytes: &[u8]) -> Self {
        Self(bytes.into())
    }
}

impl AsRef<[u8]> for Artwork {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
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

impl Store {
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
    ) -> AppResult<()> {
        let bytes = artwork::encode(entries)?;
        let next = FILE.replace_stamped(
            &self.root,
            &bytes,
            self.version,
            || {
                // The modal owner already validated the parent. Recheck the
                // leaf without pumping Known-Folder COM under a model borrow.
                if !snapshot::current(&item.source, item.version) {
                    return Err("项目已改变，请重新选择".into());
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
