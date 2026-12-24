//! DISP is small enough to read while listing. FREE describes every loose
//! item; only LAYO owns identities and restorable positions.
use super::store::Snapshot;
use crate::{
    AppResult,
    model::{Desktop, LayoutRecord, Rect},
    screens::Layout,
    settings::{ArchiveDisplay, ArchiveScreen},
};
use std::collections::HashMap;

pub(super) const DISPLAY_MAX: usize = 4 + 64 * 12;
pub(super) const LOOSE_MAX: usize = 16 << 20;
const UNKEYED: u32 = u32::MAX;
const BAD: &str = "存档中的屏幕或散落图标信息无效";

fn field(bytes: &mut Vec<u8>, text: &str) -> AppResult<()> {
    // A shell fallback display name can itself be a path.
    let leaf = text.rsplit(['/', '\\']).next().unwrap_or_default();
    bytes.extend(u16::try_from(leaf.len()).map_err(|_| BAD)?.to_le_bytes());
    bytes.extend(leaf.as_bytes());
    Ok(())
}

pub(super) fn capture(
    desktop: &Desktop,
    record: &LayoutRecord,
    layout: &Layout,
    bounds: &[Rect],
) -> AppResult<(Vec<u8>, Vec<u8>)> {
    let mut display = vec![0u8; 4];
    for (screen, area) in layout.monitors.iter().zip(bounds) {
        display.extend((area.right - area.left).to_le_bytes());
        display.extend((area.bottom - area.top).to_le_bytes());
        display.extend(screen.dpi.to_le_bytes());
    }

    let rows: HashMap<_, _> = record.keys().zip(0u32..).collect();
    let mut loose = Vec::new();
    let mut count = 0u32;
    for (id, item) in desktop.layout_items().iter().enumerate() {
        // Includes hidden desktop icons; excludes dormant tabs and folded
        // panels, even though those items also reserve positions in LAYO.
        if desktop.board.owner(id).is_some() {
            continue;
        }
        let screen = desktop.screen(id);
        let index = layout
            .monitors
            .iter()
            .position(|m| m.id == screen.id)
            .ok_or(BAD)?;
        let icon = desktop.icon_frame(id).icon;
        let row = match &item.key {
            Some(key) => *rows.get(key).ok_or(BAD)?,
            None => UNKEYED,
        };
        loose.extend(row.to_le_bytes());
        loose.extend((index as u16).to_le_bytes());
        loose.extend(
            u16::try_from(icon.right - icon.left)
                .map_err(|_| BAD)?
                .to_le_bytes(),
        );
        if row == UNKEYED {
            let area = bounds.get(index).ok_or(BAD)?;
            loose.extend((icon.left - area.left).to_le_bytes());
            loose.extend((icon.top - area.top).to_le_bytes());
        }
        field(&mut loose, desktop.display_name(id))?;
        field(&mut loose, &item.kind)?;
        count += 1;
        if loose.len() > LOOSE_MAX {
            return Err("散落图标信息过大".into());
        }
    }
    display[..4].copy_from_slice(&count.to_le_bytes());
    Ok((display, loose))
}

fn take<const N: usize>(bytes: &mut &[u8]) -> AppResult<[u8; N]> {
    let (value, tail) = bytes.split_first_chunk().ok_or(BAD)?;
    *bytes = tail;
    Ok(*value)
}

pub(super) fn summary(mut bytes: &[u8]) -> AppResult<ArchiveDisplay> {
    if !(16..=DISPLAY_MAX).contains(&bytes.len()) {
        return Err(BAD.into());
    }
    let loose = u32::from_le_bytes(take(&mut bytes)?) as usize;
    if loose > 100_000 {
        return Err(BAD.into());
    }
    let mut screens = Vec::new();
    while !bytes.is_empty() {
        let width = u32::from_le_bytes(take(&mut bytes)?);
        let height = u32::from_le_bytes(take(&mut bytes)?);
        let dpi = u32::from_le_bytes(take(&mut bytes)?);
        if !(1..=i32::MAX as u32).contains(&width)
            || !(1..=i32::MAX as u32).contains(&height)
            || !(12..=1920).contains(&dpi)
        {
            return Err(BAD.into());
        }
        screens.push(ArchiveScreen { width, height, dpi });
    }
    Ok(ArchiveDisplay { screens, loose })
}

// FSIZ references LAYO identities, never paths. In particular an archive
// cannot direct the background worker to a directory outside the live list.
const SIZE_ROW: usize = 20;
pub(super) const SIZES_MAX: usize = 100_000 * SIZE_ROW;

pub(super) fn sizes(d: &Desktop, record: &LayoutRecord) -> Vec<u8> {
    let by_key: HashMap<_, _> = d
        .layout_items()
        .iter()
        .enumerate()
        .filter_map(|(id, item)| {
            Some((
                item.key.as_ref()?,
                (item.modified?, d.board.folder_size(id)?),
            ))
        })
        .collect();
    let mut bytes = Vec::new();
    for (index, key) in record.keys().enumerate() {
        if let Some(&(time, total)) = by_key.get(key) {
            bytes.extend((index as u32).to_le_bytes());
            bytes.extend(time.to_le_bytes());
            bytes.extend(total.to_le_bytes());
        }
    }
    bytes
}

fn size_rows(data: &Snapshot) -> impl Iterator<Item = (usize, u64, u64)> + '_ {
    data.sizes.chunks_exact(SIZE_ROW).map(|row| {
        (
            u32::from_le_bytes(row[..4].try_into().unwrap()) as usize,
            u64::from_le_bytes(row[4..12].try_into().unwrap()),
            u64::from_le_bytes(row[12..].try_into().unwrap()),
        )
    })
}

pub(super) fn restore_sizes(
    data: &Snapshot,
    record: &LayoutRecord,
    live: &Desktop,
    d: &mut Desktop,
) {
    let keys: Vec<_> = record.keys().collect();
    let saved: HashMap<_, _> = size_rows(data)
        .filter_map(|(i, t, n)| Some((*keys.get(i)?, (t, n))))
        .collect();
    let mut hints = HashMap::new();
    let updates: Vec<_> = d
        .layout_items()
        .iter()
        .enumerate()
        .filter_map(|(id, item)| {
            if item.kind != "1" {
                return None;
            }
            if let Some(n) = live.board.folder_size(id) {
                return Some((id, Some(n)));
            }
            let &(time, total) = saved.get(item.key.as_ref()?)?;
            if item.modified == Some(time) {
                hints.insert(id, total);
            }
            None
        })
        .collect();
    d.board.restore_size_hints(hints);
    d.update_folder_sizes(&updates);
}

pub(super) fn validate(data: &Snapshot) -> AppResult<()> {
    let mut last = None;
    if !data.sizes.len().is_multiple_of(SIZE_ROW) {
        return Err(BAD.into());
    }
    for (index, _, total) in size_rows(data) {
        if index >= data.icons || last.is_some_and(|i| i >= index) || total >= u64::MAX - 1 {
            return Err(BAD.into());
        }
        last = Some(index);
    }
    if data.display.is_empty() && data.loose.is_empty() {
        return Ok(()); // Four-part legacy archive.
    }
    let display = summary(&data.display)?;
    let mut bytes = data.loose.as_slice();
    let mut seen = vec![false; data.icons];
    for _ in 0..display.loose {
        let row = u32::from_le_bytes(take(&mut bytes)?);
        let screen = u16::from_le_bytes(take(&mut bytes)?) as usize;
        let size = u16::from_le_bytes(take(&mut bytes)?);
        if screen >= display.screens.len() || size == 0 {
            return Err(BAD.into());
        }
        if row == UNKEYED {
            // Descriptive coordinates only. Never match by name or index.
            take::<8>(&mut bytes)?;
        } else if std::mem::replace(seen.get_mut(row as usize).ok_or(BAD)?, true) {
            return Err(BAD.into());
        }
        for _ in 0..2 {
            let len = u16::from_le_bytes(take(&mut bytes)?) as usize;
            let (text, tail) = bytes.split_at_checked(len).ok_or(BAD)?;
            if std::str::from_utf8(text)
                .map_err(|_| BAD)?
                .contains(['/', '\\', '\0'])
            {
                return Err(BAD.into());
            }
            bytes = tail;
        }
    }
    if !bytes.is_empty() {
        return Err(BAD.into());
    }
    Ok(())
}
