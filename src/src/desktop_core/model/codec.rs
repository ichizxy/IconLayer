//! On-disk layout format, including generation and checksum.
//! [`super::recovery`] selects the slots. The host handles writer exclusion,
//! file reads, staged writes and publication.
use super::*;
type Result<T> = std::result::Result<T, String>;

const MAGIC: &[u8; 4] = b"ILYT";
pub const HEADER_LEN: usize = MAGIC.len() + 1;
pub const VERSION: u8 = 2;
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_ROWS: usize = 100_000;
const INVALID: &str = "布局记录损坏";

/// Also works on just the header of an oversized slot. A future slot must
/// not be quarantined or overwritten by a host that cannot read it.
pub fn version(header: &[u8]) -> Option<u8> {
    header.strip_prefix(MAGIC)?.first().copied()
}

// Length-prefixed fields are bounded independently of the enclosing file.
// v1 held aligned rows and columns at physical DPI; v2 adds free offsets,
// measured fallback DPI and view options. Both have a CRC over all fields.
fn field(bytes: &mut Vec<u8>, value: &[u8]) -> Result<()> {
    let length = u16::try_from(value.len()).map_err(|_| INVALID)?;
    bytes.extend(length.to_le_bytes());
    bytes.extend(value);
    Ok(())
}

pub fn encode(record: &LayoutRecord, generation: u64) -> Result<Vec<u8>> {
    if record.rows.len() > MAX_ROWS || generation == 0 {
        return Err(INVALID.into());
    }
    let mut bytes = MAGIC.to_vec();
    bytes.push(VERSION);
    bytes.extend(generation.to_le_bytes());
    let view = record.view;
    bytes.push(match view.size {
        IconSize::Small => 0,
        IconSize::Medium => 1,
        IconSize::Large => 2,
    });
    bytes.push((view.visible as u8) | ((view.auto as u8) << 1) | ((view.grid as u8) << 2));
    bytes.push(match view.sort {
        None => 0,
        Some(Sort::Name) => 1,
        Some(Sort::Type) => 2,
        Some(Sort::Size) => 3,
        Some(Sort::Modified) => 4,
        Some(Sort::NameDescending) => 5,
        Some(Sort::TypeDescending) => 6,
        Some(Sort::SizeDescending) => 7,
        Some(Sort::ModifiedAscending) => 8,
    });
    let count = record.rows.len() as u32;
    let focus = record
        .rows
        .iter()
        .position(|(k, _)| Some(k) == record.focus.as_ref())
        .map_or(count, |i| i as u32);
    bytes.extend(count.to_le_bytes());
    bytes.extend(focus.to_le_bytes());
    let mut keys = BTreeSet::new();
    for (key, home) in &record.rows {
        if key.identity.is_empty() || !keys.insert(key) {
            return Err(INVALID.into());
        }
        field(&mut bytes, &key.identity)?;
        field(&mut bytes, &key.leaf)?;
        field(&mut bytes, home.screen.as_bytes())?;
        let r = home.work;
        for i in [r.left, r.top, r.right, r.bottom, home.col, home.row] {
            bytes.extend(i.to_le_bytes());
        }
        bytes.extend(home.physical.to_le_bytes());
        bytes.extend(home.measured.to_le_bytes());
        bytes.extend(home.dx.to_le_bytes());
        bytes.extend(home.dy.to_le_bytes());
        if bytes.len() > MAX_BYTES - 4 {
            return Err("布局记录过大".into());
        }
    }
    let checksum = crc32fast::hash(&bytes);
    bytes.extend(checksum.to_le_bytes());
    Ok(bytes)
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn read<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (value, tail) = self.0.split_first_chunk::<N>().ok_or(INVALID)?;
        self.0 = tail;
        Ok(*value)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.read::<1>()?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.read()?))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.read()?))
    }
    fn field(&mut self) -> Result<Vec<u8>> {
        let length = u16::from_le_bytes(self.read()?) as usize;
        let (data, tail) = self.0.split_at_checked(length).ok_or(INVALID)?;
        self.0 = tail;
        Ok(data.to_vec())
    }
}

pub fn decode(bytes: &[u8]) -> Result<(u64, LayoutRecord)> {
    read_layout(bytes, false)
}

/// Native archives may inherit Explorer auto-arrange without a local sort.
/// Preview slots must still have a reproducible sort when auto is enabled.
pub fn decode_archive(bytes: &[u8]) -> Result<LayoutRecord> {
    let (generation, record) = read_layout(bytes, true)?;
    if generation != 1 || version(bytes) != Some(VERSION) {
        return Err(INVALID.into());
    }
    Ok(record)
}

fn read_layout(bytes: &[u8], native: bool) -> Result<(u64, LayoutRecord)> {
    let (payload, crc) = bytes.split_last_chunk::<4>().ok_or(INVALID)?;
    if crc32fast::hash(payload) != u32::from_le_bytes(*crc) {
        return Err(INVALID.into());
    }
    let mut r = Reader(payload);
    if r.read::<4>()? != *MAGIC {
        return Err(INVALID.into());
    }
    let version = r.byte()?;
    let generation = u64::from_le_bytes(r.read()?);
    if !(1..=VERSION).contains(&version) || generation == 0 {
        return Err(INVALID.into());
    }
    let mut view = View::default();
    if version == 2 {
        view.size = match r.byte()? {
            0 => IconSize::Small,
            1 => IconSize::Medium,
            2 => IconSize::Large,
            _ => return Err(INVALID.into()),
        };
        let flags = r.byte()?;
        view.visible = flags & 1 != 0;
        view.auto = flags & 2 != 0;
        view.grid = flags & 4 != 0;
        view.sort = match r.byte()? {
            0 => None,
            1 => Some(Sort::Name),
            2 => Some(Sort::Type),
            3 => Some(Sort::Size),
            4 => Some(Sort::Modified),
            5 => Some(Sort::NameDescending),
            6 => Some(Sort::TypeDescending),
            7 => Some(Sort::SizeDescending),
            8 => Some(Sort::ModifiedAscending),
            _ => return Err(INVALID.into()),
        };
        if flags > 7 || view.auto && !native && (!view.grid || view.sort.is_none()) {
            return Err(INVALID.into());
        }
    }
    let count = r.u32()? as usize;
    let focus = r.u32()? as usize;
    if count > MAX_ROWS || focus > count {
        return Err(INVALID.into());
    }
    let mut rows = Vec::new();
    let mut keys = BTreeSet::new();
    for _ in 0..count {
        let key = ObjectKey {
            identity: r.field()?,
            leaf: r.field()?,
        };
        let screen = String::from_utf8(r.field()?).map_err(|_| INVALID)?;
        let work = Rect {
            left: r.i32()?,
            top: r.i32()?,
            right: r.i32()?,
            bottom: r.i32()?,
        };
        let (col, row, physical) = (r.i32()?, r.i32()?, r.u32()?);
        let (measured, dx, dy) = if version == 2 {
            (r.u32()?, r.i32()?, r.i32()?)
        } else {
            (physical, 0, 0)
        };
        if key.identity.is_empty()
            || !keys.insert(key.clone())
            || screen.is_empty()
            || screen.starts_with("transient:")
            || !(12..=1920).contains(&physical)
            || !(12..=1920).contains(&measured)
            || work.right <= work.left
            || work.bottom <= work.top
            || !(0..work.right.saturating_sub(work.left)).contains(&col)
            || !(0..work.bottom.saturating_sub(work.top)).contains(&row)
            || dx.unsigned_abs() > 4096
            || dy.unsigned_abs() > 4096
        {
            return Err(INVALID.into());
        }
        rows.push((
            key,
            Home {
                screen,
                work,
                physical,
                measured,
                col,
                row,
                dx,
                dy,
            },
        ));
    }
    if !r.0.is_empty() {
        return Err(INVALID.into());
    }
    let focus = rows.get(focus).map(|(k, _)| k.clone());
    Ok((generation, LayoutRecord { view, rows, focus }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(col: i32) -> LayoutRecord {
        let object = ObjectKey {
            identity: vec![1, 2, 3],
            leaf: vec![0xff, 0xdc],
        };
        LayoutRecord {
            view: View::default(),
            rows: vec![(
                object.clone(),
                Home {
                    screen: "副屏 B".into(),
                    work: Rect {
                        left: -1000,
                        right: 0,
                        top: -200,
                        bottom: 600,
                    },
                    physical: 144,
                    measured: 144,
                    col,
                    row: 1,
                    dx: 0,
                    dy: 0,
                },
            )],
            focus: Some(object),
        }
    }

    #[test]
    fn invalid_dimensions_duplicate_keys_and_every_truncation_are_rejected() {
        let mut bad = sample(0);
        bad.rows[0].1.measured = 0;
        assert!(decode(&encode(&bad, 3).unwrap()).is_err());
        bad.rows.push(bad.rows[0].clone());
        assert!(encode(&bad, 1).is_err());
        let bytes = encode(&sample(0), 3).unwrap();
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end]).is_err());
        }
    }

    #[test]
    fn sort_round_trip_keeps_legacy_codes_and_default_directions() {
        let mut state = sample(1);
        for (code, sort) in [
            None,
            Some(Sort::Name),
            Some(Sort::Type),
            Some(Sort::Size),
            Some(Sort::Modified),
            Some(Sort::NameDescending),
            Some(Sort::TypeDescending),
            Some(Sort::SizeDescending),
            Some(Sort::ModifiedAscending),
        ]
        .into_iter()
        .enumerate()
        {
            state.view.sort = sort;
            let bytes = encode(&state, 3).unwrap();
            // Header, generation, size, flags, sort.
            assert_eq!(bytes[HEADER_LEN + 8 + 2] as usize, code);
            assert_eq!(decode(&bytes).unwrap().1.view.sort, sort);
        }
    }

    #[test]
    fn non_default_view_and_free_offsets_round_trip() {
        let mut state = sample(1);
        state.view = View {
            visible: false,
            grid: false,
            auto: false,
            size: IconSize::Small,
            sort: Some(Sort::Modified),
        };
        state.rows[0].1.measured = 96;
        state.rows[0].1.dx = -34;
        state.rows[0].1.dy = 12;
        assert_eq!(decode(&encode(&state, 2).unwrap()).unwrap(), (2, state));
    }
}
