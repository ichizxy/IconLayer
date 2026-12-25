//! File facts come from the same snapshot as the sort keys. Resolve only
//! extension associations; never open an item or enumerate a directory here.
use super::*;
use crate::model::{LayoutItem, Sort, board::Details};
use windows::{
    Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        UI::Shell::{ASSOCF_NONE, ASSOCSTR_FRIENDLYDOCNAME, AssocQueryStringW},
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

#[derive(PartialEq, Eq)]
pub(super) struct Row {
    modified: String,
    extension: String,
    kind: &'static str,
    size: String,
}

impl Row {
    pub(super) fn new(item: &LayoutItem, folder_size: Option<u64>, hint: Option<u64>) -> Self {
        let ext = item.extension();
        Self {
            modified: item.modified.and_then(date).unwrap_or_default(),
            extension: if ext.is_empty() {
                String::new()
            } else {
                format!(".{ext}")
            },
            kind: match item.kind.as_str() {
                "1" => "文件夹",
                "2" => "文件",
                _ => "",
            },
            size: item
                .size
                .or(folder_size)
                .map(size)
                .or_else(|| hint.map(|n| format!("≈{}", size(n))))
                .unwrap_or_default(),
        }
    }
}

fn date(ticks: u64) -> Option<String> {
    if ticks == 0 {
        return None;
    }
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&time, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(format!(
        "{}/{}/{} {}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
    ))
}

fn size(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB", "EB"] {
        if n < 1024. {
            let value = if n < 10. {
                format!("{n:.1}")
            } else {
                format!("{n:.0}")
            };
            return format!("{} {unit}", value.trim_end_matches(".0"));
        }
        n /= 1024.;
    }
    unreachable!()
}

fn file_type(ext: &str) -> String {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_FRIENDLYDOCNAME,
            &HSTRING::from(ext),
            PCWSTR::null(),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    if result.0 == 0 && len > 1 && len as usize <= buf.len() {
        return String::from_utf16_lossy(&buf[..len as usize - 1]);
    }
    format!("{} 文件", ext[1..].to_uppercase())
}

pub(super) fn chrome(
    out: &mut Paint<'_>,
    text: &mut typography::Cache,
    f: &PanelFrame,
    c: Palette,
    table: &Details,
) -> AppResult<()> {
    let d = |n| dp(f.dpi, n);
    let view = f.content;
    if table.limit > 0 {
        let track = inset(table.track, d(5));
        round(
            out,
            Rect {
                left: table.track.left,
                right: table.track.right,
                ..track
            },
            d(1),
            fade(c.ink, 32),
        );
        let pad = if f.hot == Some(Part::Pan) { d(3) } else { d(4) };
        design::thumb(
            out,
            f,
            c,
            Rect {
                top: table.thumb.top + pad,
                bottom: table.thumb.bottom - pad,
                ..table.thumb
            },
        );
    }
    let heading = Rect {
        left: view.left,
        right: view.right,
        ..table.columns[0].1
    };
    let Some(mut out) = out.clipped(heading) else {
        return Ok(());
    };
    let rule = fade(c.ink, 45);
    round(
        &mut out,
        rect(view.left, heading.bottom - 1, w(view), 1),
        0,
        rule,
    );
    for ((col, r), label) in table
        .columns
        .into_iter()
        .zip(crate::shelf::DETAIL_FIELDS.map(|(_, name)| name))
    {
        if w(r) == 0 {
            continue;
        }
        let clip = if col == Sort::Name {
            r
        } else {
            Rect {
                left: table.split(),
                ..heading
            }
        };
        let Some(mut out) = out.clipped(clip) else {
            continue;
        };
        if f.resizing_column.is_none() && f.hot == Some(Part::Column(col)) {
            round(&mut out, inset(r, d(2)), d(5), fade(c.ink, 22));
        }
        let resizing = f
            .resizing_column
            .map_or(f.hot == Some(Part::Divider(col)), |field| field == col);
        let line = if resizing { d(2).max(2) } else { 1 };
        let pad = if resizing { d(3) } else { h(r) / 4 };
        round(
            &mut out,
            rect(r.right - line, r.top + pad, line, h(r) - pad * 2),
            0,
            if resizing { c.accent } else { rule },
        );
        let active = f.sort.map(Sort::default_order) == Some(col);
        let right = col == Sort::Size;
        let color = if active { c.ink } else { c.secondary };
        let em = d(f.style.font_size);
        let mut area = Rect {
            left: r.left + d(8),
            right: r.right - d(8),
            ..r
        };
        if col == Sort::Name {
            area.left += d((f.style.icon_size / 2).max(16) + 4);
        }
        if active {
            let up = f.sort == Some(col) && col != Sort::Modified
                || f.sort == Some(Sort::ModifiedAscending);
            let len = em * label.chars().count() as i32;
            let x = if right {
                (area.right - len - d(10)).max(area.left + d(3))
            } else {
                (area.left + len + d(10)).min(area.right - d(3))
            };
            let y = r.top + h(r) / 2;
            let dy = if up { 1. } else { -1. } * (em as f32 / 7.);
            let x = x as f32;
            let y = y as f32;
            for side in [-1., 1.] {
                chrome::stroke(
                    &mut out,
                    (x + side * dy * 2., y + dy),
                    (x, y - dy),
                    em as f32 / 9.,
                    color,
                );
            }
            if right {
                area.left = (x as i32) + d(4);
            } else {
                area.right = (x as i32) - d(4);
            }
        }
        text.draw(
            &mut out,
            area,
            label,
            Type {
                center: if right { 510 } else { 0 },
                strong: active,
                ..Type::new(em, c.text(color))
            },
        )?;
    }
    Ok(())
}

impl Content<'_> {
    pub(super) fn metadata(
        &self,
        out: &mut Paint<'_>,
        cache: &mut Cache,
        slot: &Slot,
        frame: &Frame,
        table: &Details,
        row: &Row,
    ) -> AppResult<()> {
        let f = self.panel;
        let alpha = if self.colors.high.is_some() {
            255
        } else if f.paint.closed != 0 || !f.paint.slots.is_empty() {
            (u32::from(slot.alpha) * 2).saturating_sub(255)
        } else {
            slot.alpha.into()
        };
        let ink = match self.scene.contrast {
            Some(c) if frame.selected => Some(c.active_text),
            _ => self.colors.text(self.colors.secondary),
        };
        let pad = dp(f.dpi, 8);
        for &(col, r) in &table.columns[1..] {
            if w(r) == 0 {
                continue;
            }
            let area = Rect {
                left: r.left + pad,
                right: r.right - pad,
                ..slot.bounds
            };
            if !area.overlaps(out.clip()) {
                continue;
            }
            let value = match col {
                Sort::Modified => &row.modified,
                Sort::Type if row.extension.is_empty() => row.kind,
                Sort::Type => {
                    if cache.types.len() >= 512 {
                        cache.types.clear();
                    }
                    cache
                        .types
                        .entry(row.extension.clone())
                        .or_insert_with(|| file_type(&row.extension))
                        .as_str()
                }
                Sort::Extension => &row.extension,
                Sort::Size => &row.size,
                _ => unreachable!(),
            };
            cache.text.draw(
                out,
                area,
                value,
                Type {
                    center: if col == Sort::Size { 510 } else { 0 },
                    alpha,
                    tail: true,
                    ..Type::new(dp(f.dpi, f.style.font_size), ink)
                },
            )?;
        }
        Ok(())
    }
}
