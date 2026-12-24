//! On-disk container; section contents belong to the host codecs.
use super::{super::metadata, ArchiveInfo, ArchiveKind, Snapshot};
use crate::AppResult;
use std::io::{Read, Seek, SeekFrom};
use windows::Win32::Foundation::SYSTEMTIME;

const HEADER: usize = 40;
const ENTRY: usize = 20;
const MAX_PARTS: usize = 64;
const REQUIRED: u16 = 1;
const OPTIONAL: u16 = 0;
const LIMIT: u64 = 128 << 20;
const BAD: &str = "存档已损坏或版本不受支持";

#[derive(Clone, Copy)]
struct Part {
    tag: [u8; 4],
    version: u16,
    flags: u16,
    max: usize,
}

// Derive both borrow directions from the same field order. Optional fields
// default to empty; an empty optional payload occupies no directory entry.
macro_rules! sections {
    ($($field:ident: $tag:literal, $version:literal, $flags:ident, $max:expr;)+) => {
        const PARTS: &[Part] = &[
            $(Part { tag: *$tag, version: $version, flags: $flags, max: $max },)+
        ];
        fn blocks(data: &Snapshot) -> [&[u8]; PARTS.len()] {
            [$(data.$field.as_slice(),)+]
        }
        fn buffers(data: &mut Snapshot) -> [&mut Vec<u8>; PARTS.len()] {
            [$(&mut data.$field,)+]
        }
    };
}

sections! {
    layout:  b"LAYO", 1, REQUIRED, 32 << 20;
    artwork: b"ARTW", 1, REQUIRED, 64 << 20;
    shelf:   b"SHLF", 1, REQUIRED, 16 << 20;
    styles:  b"STYL", 1, REQUIRED, 1 << 20;
    display: b"DISP", 1, OPTIONAL, metadata::DISPLAY_MAX;
    loose:   b"FREE", 1, OPTIONAL, metadata::LOOSE_MAX;
    sizes:   b"FSIZ", 1, OPTIONAL, metadata::SIZES_MAX;
}

fn counts(icons: usize, custom: usize, panels: usize) -> AppResult<()> {
    if icons > 100_000 || custom > 8192 || panels > 128 {
        return Err(BAD.into());
    }
    Ok(())
}

pub(super) fn encode(
    data: &Snapshot,
    stamp: u64,
    kind: ArchiveKind,
    time: SYSTEMTIME,
) -> AppResult<(Vec<u8>, impl Iterator<Item = &[u8]>)> {
    encode_parts(data, stamp, kind, time, PARTS.iter().zip(blocks(data)))
}

fn encode_parts<'a>(
    data: &Snapshot,
    stamp: u64,
    kind: ArchiveKind,
    time: SYSTEMTIME,
    parts: impl Iterator<Item = (&'a Part, &'a [u8])> + Clone,
) -> AppResult<(Vec<u8>, impl Iterator<Item = &'a [u8]>)> {
    counts(data.icons, data.custom, data.panels)?;
    metadata::validate(data)?;
    let parts = parts.filter(|(part, block)| part.flags == REQUIRED || !block.is_empty());
    let n = parts.clone().count();
    if n > MAX_PARTS {
        return Err(BAD.into());
    }
    let mut offset = HEADER + ENTRY * n + 4;
    let mut out = Vec::with_capacity(offset);
    out.extend(b"ILAR");
    out.extend(1u16.to_le_bytes());
    out.extend((n as u16).to_le_bytes());
    let flag = match kind {
        ArchiveKind::Manual => 0,
        ArchiveKind::Recovery => 1,
        ArchiveKind::Daily => 2,
    };
    for n in [flag, data.icons, data.custom, data.panels] {
        out.extend((n as u32).to_le_bytes());
    }
    date(time.wYear, time.wMonth, time.wDay)?;
    out.extend(time.wYear.to_le_bytes());
    out.extend([
        time.wMonth as u8,
        time.wDay as u8,
        time.wHour as u8,
        time.wMinute as u8,
        time.wSecond as u8,
        0,
    ]);
    created(&out[24..])?;
    out.extend(stamp.to_le_bytes());
    for (part, block) in parts.clone() {
        if block.len() > part.max || block.len() as u64 > LIMIT - offset as u64 {
            return Err("存档分区过大".into());
        }
        out.extend(part.tag);
        out.extend(part.version.to_le_bytes());
        out.extend(part.flags.to_le_bytes());
        out.extend((offset as u32).to_le_bytes());
        out.extend((block.len() as u32).to_le_bytes());
        out.extend(crc32fast::hash(block).to_le_bytes());
        offset += block.len();
    }
    out.extend(crc32fast::hash(&out).to_le_bytes());
    Ok((out, parts.map(|(_, block)| block)))
}

struct Entry {
    tag: [u8; 4],
    slot: Option<usize>,
    offset: u64,
    len: usize,
    crc: u32,
}

pub(super) struct Index {
    pub info: ArchiveInfo,
    pub crc: u32,
    pub day: u32,
    entries: Vec<Entry>,
}

fn word(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn number(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}

pub(super) fn date(year: u16, month: u16, day: u16) -> AppResult<u32> {
    let days = match month {
        2 if year.is_multiple_of(400) || year.is_multiple_of(4) && !year.is_multiple_of(100) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    if year < 1970 || day == 0 || day > days {
        return Err(BAD.into());
    }
    Ok(u32::from(year) * 10_000 + u32::from(month) * 100 + u32::from(day))
}

fn created(b: &[u8]) -> AppResult<String> {
    let year = word(b);
    let [month, day, h, m, s, reserved]: [u8; 6] = b[2..8].try_into().unwrap();
    if h > 23 || m > 59 || s > 59 || reserved != 0 {
        return Err(BAD.into());
    }
    Ok(format!(
        "{year:04}-{month:02}-{day:02} {h:02}:{m:02}:{s:02}"
    ))
}

pub(super) fn index(input: &mut impl Read, size: u64) -> AppResult<Index> {
    index_parts(input, size, PARTS)
}

pub(super) fn read_error(error: std::io::Error) -> &'static str {
    if error.kind() == std::io::ErrorKind::UnexpectedEof {
        BAD
    } else {
        super::IO
    }
}

fn index_parts(input: &mut impl Read, size: u64, parts: &[Part]) -> AppResult<Index> {
    if size > LIMIT {
        return Err(BAD.into());
    }
    let mut head = [0; HEADER];
    input.read_exact(&mut head).map_err(read_error)?;
    let n = word(&head[6..]) as usize;
    let flags = number(&head[8..]);
    if &head[..4] != b"ILAR" || word(&head[4..]) != 1 || n > MAX_PARTS {
        return Err(BAD.into());
    }
    let kind = match flags {
        0 => ArchiveKind::Manual,
        1 => ArchiveKind::Recovery,
        2 => ArchiveKind::Daily,
        _ => return Err(BAD.into()),
    };
    let mut table = vec![0; n * ENTRY + 4];
    input.read_exact(&mut table).map_err(read_error)?;
    let mut hash = crc32fast::Hasher::new();
    hash.update(&head);
    hash.update(&table[..n * ENTRY]);
    let crc = number(&table[n * ENTRY..]);
    if hash.finalize() != crc {
        return Err(BAD.into());
    }
    let stamp = u64::from_le_bytes(head[32..].try_into().unwrap());
    let day = date(word(&head[24..]), head[26].into(), head[27].into())?;
    let info = ArchiveInfo {
        id: super::id(stamp, kind),
        created: created(&head[24..])?,
        icons: number(&head[12..]) as usize,
        custom: number(&head[16..]) as usize,
        panels: number(&head[20..]) as usize,
        kind,
        display: None,
    };
    counts(info.icons, info.custom, info.panels)?;
    let mut offset = (HEADER + table.len()) as u64;
    let mut entries: Vec<Entry> = Vec::with_capacity(n);
    let mut missing = parts.iter().filter(|part| part.flags == REQUIRED).count();
    for row in table.chunks_exact(ENTRY) {
        let tag: [u8; 4] = row[..4].try_into().unwrap();
        let version = word(&row[4..]);
        let flags = word(&row[6..]);
        let len = number(&row[12..]) as usize;
        if u64::from(number(&row[8..])) != offset
            || version == 0
            || entries.iter().any(|e| e.tag == tag)
        {
            return Err(BAD.into());
        }
        let slot = parts.iter().position(|part| part.tag == tag);
        if let Some(i) = slot {
            let part = parts[i];
            if len > part.max
                || version != part.version
                || flags != part.flags
                || flags == OPTIONAL && len == 0
            {
                return Err(BAD.into());
            }
            if flags == REQUIRED {
                missing -= 1;
            }
        } else if flags != OPTIONAL {
            return Err(BAD.into());
        }
        entries.push(Entry {
            tag,
            slot,
            offset,
            len,
            crc: number(&row[16..]),
        });
        offset += len as u64;
    }
    if missing != 0 || offset != size {
        return Err(BAD.into());
    }
    Ok(Index {
        info,
        entries,
        crc,
        day,
    })
}

impl Index {
    pub(super) fn summary(mut self, input: &mut (impl Read + Seek)) -> AppResult<ArchiveInfo> {
        if let Some(entry) = self.entries.iter().find(|e| &e.tag == b"DISP") {
            // Seek directly: no artwork, identities or file names in a listing.
            let mut buf = [0; metadata::DISPLAY_MAX];
            let bytes = buf.get_mut(..entry.len).ok_or(BAD)?;
            input.seek(SeekFrom::Start(entry.offset)).map_err(|_| BAD)?;
            input.read_exact(bytes).map_err(|_| BAD)?;
            if crc32fast::hash(bytes) != entry.crc {
                return Err(BAD.into());
            }
            self.info.display = Some(metadata::summary(bytes)?);
        }
        Ok(self.info)
    }

    // Only retire containers entirely understood by this writer. Stream the
    // payload rather than allocating a third copy of a large artwork table.
    pub(super) fn confirm_previous(&self, input: &mut impl Read) -> AppResult<()> {
        if self.entries.iter().any(|entry| entry.slot.is_none()) {
            return Err(BAD.into());
        }
        self.decode(input, false).map(drop)
    }

    pub fn read(self, input: &mut impl Read) -> AppResult<Snapshot> {
        self.decode(input, true)
    }

    fn decode(&self, input: &mut impl Read, full: bool) -> AppResult<Snapshot> {
        let mut data = Snapshot {
            icons: self.info.icons,
            custom: self.info.custom,
            panels: self.info.panels,
            ..Snapshot::default()
        };
        self.read_into(input, &mut buffers(&mut data), full)?;
        metadata::validate(&data)?;
        Ok(data)
    }

    fn read_into(
        &self,
        input: &mut impl Read,
        targets: &mut [&mut Vec<u8>],
        full: bool,
    ) -> AppResult<()> {
        let mut scratch = [0u8; 16 << 10];
        for entry in &self.entries {
            let mut hash = crc32fast::Hasher::new();
            let keep = full || matches!(&entry.tag, b"DISP" | b"FREE" | b"FSIZ");
            if keep && let Some(buf) = entry.slot.and_then(|i| targets.get_mut(i)) {
                buf.try_reserve_exact(entry.len)
                    .map_err(|_| "存档读取内存不足")?;
                buf.resize(entry.len, 0);
                for chunk in buf.chunks_mut(256 << 10) {
                    input.read_exact(chunk).map_err(|_| BAD)?;
                    hash.update(chunk);
                }
            } else {
                let mut left = entry.len;
                while left > 0 {
                    let n = left.min(scratch.len());
                    input.read_exact(&mut scratch[..n]).map_err(|_| BAD)?;
                    hash.update(&scratch[..n]);
                    left -= n;
                }
            }
            if hash.finalize() != entry.crc {
                return Err(BAD.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod extension {
    use super::*;

    // An extra field only in this fixture, bound exactly like a host field.
    #[derive(Default)]
    struct Snapshot {
        next: Vec<u8>,
    }

    sections! {
        next: b"NEXT", 2, OPTIONAL, 3;
    }

    fn write(next: &[u8]) -> AppResult<Vec<u8>> {
        let data = super::Snapshot {
            styles: vec![4],
            ..super::Snapshot::default()
        };
        let extra = Snapshot {
            next: next.to_vec(),
        };
        let parts = super::PARTS
            .iter()
            .zip(super::blocks(&data))
            .chain(PARTS.iter().zip(blocks(&extra)));
        let (mut file, payload) =
            encode_parts(&data, 1, ArchiveKind::Recovery, super::super::now(), parts)?;
        for block in payload {
            file.extend(block);
        }
        Ok(file)
    }

    #[test]
    fn archive_optional_section_is_compatible_in_both_directions() -> AppResult<()> {
        let schema = [super::PARTS, PARTS].concat();
        assert!(write(b"long").is_err());
        for next in [b"".as_slice(), b"ext"] {
            let file = write(next)?;
            let size = file.len() as u64;
            let mut input = file.as_slice();
            let old = index(&mut input, size)?;
            assert_eq!(
                file.len() - input.len(),
                if next.is_empty() { 124 } else { 144 }
            );
            let mut prior = input;
            assert_eq!(old.confirm_previous(&mut prior).is_ok(), next.is_empty());
            assert_eq!(old.read(&mut input)?.styles, [4]);
            assert!(input.is_empty());

            let mut input = file.as_slice();
            let new = index_parts(&mut input, size, &schema)?;
            let mut prior = input;
            new.confirm_previous(&mut prior)?;
            let mut data = super::Snapshot::default();
            let mut extra = Snapshot::default();
            let mut targets = Vec::from(super::buffers(&mut data));
            targets.extend(buffers(&mut extra));
            new.read_into(&mut input, &mut targets, true)?;
            assert_eq!(data.styles, [4]);
            assert_eq!(extra.next, next);
        }
        Ok(())
    }

    #[test]
    fn archive_optional_section_still_requires_integrity() -> AppResult<()> {
        let schema = [super::PARTS, PARTS].concat();
        let mut file = write(b"ext")?;
        let size = file.len() as u64;
        *file.last_mut().unwrap() ^= 1;
        let mut input = file.as_slice();
        assert!(index(&mut input, size)?.read(&mut input).is_err());
        let mut input = file.as_slice();
        assert!(
            index_parts(&mut input, size, &schema)?
                .confirm_previous(&mut input)
                .is_err()
        );

        *file.last_mut().unwrap() ^= 1;
        let row = HEADER + ENTRY * (word(&file[6..]) as usize - 1);
        file[row + 6..row + 8].copy_from_slice(&REQUIRED.to_le_bytes());
        let end = row + ENTRY;
        let crc = crc32fast::hash(&file[..end]);
        file[end..end + 4].copy_from_slice(&crc.to_le_bytes());
        assert!(index(&mut file.as_slice(), size).is_err());
        assert!(index_parts(&mut file.as_slice(), size, &schema).is_err());
        Ok(())
    }
}
