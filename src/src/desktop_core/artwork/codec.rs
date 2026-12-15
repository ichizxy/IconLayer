//! icons.bin: sorted keys, three length-prefixed byte strings per record,
//! then a CRC over the header and all records. Only v2 stores default links.
use super::{Entries, ObjectKey};
use crate::AppResult;

const V1: &[u8] = b"IconLayer icons 1\n";
const V2: &[u8] = b"IconLayer icons 2\n";
pub const LIMIT: usize = 64 << 20;
const MAX_RECORDS: usize = 8192;
const MAX_IDENTITY: usize = 4096;
const MAX_LEAF: usize = 1024;
const MAX_IMAGE: usize = 512 << 10;
pub const INVALID: &str = "自定义图标数据损坏或版本不兼容，未覆盖原文件";
const CAPACITY: &str = "自定义图标已达到容量上限";

fn field<'a>(bytes: &mut &'a [u8], limit: usize) -> AppResult<&'a [u8]> {
    let (length, rest) = bytes.split_first_chunk::<4>().ok_or(INVALID)?;
    *bytes = rest;
    let n = u32::from_le_bytes(*length) as usize;
    if n > limit {
        return Err(INVALID.into());
    }
    bytes.split_off(..n).ok_or_else(|| INVALID.into())
}

/// The host can share a payload with its image worker without decoding
/// pixels or retaining the entire file. Borrowed slices work too.
pub fn decode<'a, T: From<&'a [u8]>>(bytes: &'a [u8]) -> AppResult<Entries<T>> {
    let (body, crc) = bytes.split_last_chunk::<4>().ok_or(INVALID)?;
    if bytes.len() > LIMIT || crc32fast::hash(body) != u32::from_le_bytes(*crc) {
        return Err(INVALID.into());
    }
    let legacy = body.starts_with(V1);
    let mut rest = body
        .strip_prefix(if legacy { V1 } else { V2 })
        .ok_or(INVALID)?;
    let mut entries = Entries::new();
    while !rest.is_empty() {
        if entries.len() >= MAX_RECORDS {
            return Err(INVALID.into());
        }
        let key = ObjectKey {
            identity: field(&mut rest, MAX_IDENTITY)?.to_vec(),
            leaf: field(&mut rest, MAX_LEAF)?.to_vec(),
        };
        let bytes = field(&mut rest, MAX_IMAGE)?;
        if key.identity.is_empty() || bytes.is_empty() && (legacy || key.leaf.is_empty()) {
            return Err(INVALID.into());
        }
        let image = (!bytes.is_empty()).then(|| T::from(bytes));
        if entries.insert(key, image).is_some() {
            return Err(INVALID.into());
        }
    }
    Ok(entries)
}

fn encoded_size<T: AsRef<[u8]>>(entries: &Entries<T>) -> Option<usize> {
    if entries.len() > MAX_RECORDS {
        return None;
    }
    let mut size = V2.len() + size_of::<u32>(); // header and checksum
    for (key, image) in entries {
        size += 3 * size_of::<u32>();
        size = size.checked_add(key.identity.len())?;
        size = size.checked_add(key.leaf.len())?;
        size = size.checked_add(image.as_ref().map_or(0, |p| p.as_ref().len()))?;
        if size > LIMIT {
            return None;
        }
    }
    Some(size)
}

/// Only aggregate limits can be relieved by offering to clean old records.
pub fn full<T: AsRef<[u8]>>(entries: &Entries<T>) -> bool {
    encoded_size(entries).is_none()
}

pub fn encode<T: AsRef<[u8]>>(entries: &Entries<T>) -> AppResult<Vec<u8>> {
    let mut out = Vec::with_capacity(encoded_size(entries).ok_or(CAPACITY)?);
    out.extend(V2);
    for (key, image) in entries {
        let payload = image.as_ref().map_or(&[][..], AsRef::as_ref);
        if key.identity.is_empty() || payload.is_empty() && (image.is_some() || key.leaf.is_empty())
        {
            return Err(INVALID.into());
        }
        for (field, limit) in [
            (&key.identity[..], MAX_IDENTITY),
            (&key.leaf, MAX_LEAF),
            (payload, MAX_IMAGE),
        ] {
            if field.len() > limit {
                return Err(CAPACITY.into());
            }
            out.extend((field.len() as u32).to_le_bytes());
            out.extend(field);
        }
    }
    out.extend(crc32fast::hash(&out).to_le_bytes());
    Ok(out)
}
