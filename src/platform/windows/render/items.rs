use super::*;
use crate::domain::{catalog::Item, presentation::ViewMode};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

pub(super) fn draw(
    front: &mut Canvas,
    app: &BoxSession,
    view: &BoxView,
    viewport: Rect,
    ink: u32,
) -> AppResult<()> {
    for slot in 0..view.rows(app) {
        let index = slot + view.first_index(app);
        let Some(item) = app.items.get(index) else {
            if let Some(folder) = app.folder_at(index) {
                super::folders::draw(front, app, view, viewport, slot, folder, ink)?;
                continue;
            }
            break;
        };
        let bounds = view.item_bounds(app, slot);
        if !bounds.intersects(viewport) {
            continue;
        }
        if app.selected.contains(&index) {
            let accent = app.appearance.accent;
            front.fill(
                bounds.intersection(viewport),
                color(
                    u32::from(accent.r),
                    u32::from(accent.g),
                    u32::from(accent.b),
                    185,
                ),
            );
        }
        if app.keyboard_active && app.focused.as_ref() == Some(&item.target) {
            let thickness = view.px(1).max(1);
            for edge in [
                Rect {
                    height: thickness,
                    ..bounds
                },
                Rect {
                    y: bounds.y + bounds.height - thickness,
                    height: thickness,
                    ..bounds
                },
                Rect {
                    width: thickness,
                    ..bounds
                },
                Rect {
                    x: bounds.x + bounds.width - thickness,
                    width: thickness,
                    ..bounds
                },
            ] {
                front.fill(edge.intersection(viewport), ink);
            }
        }
        let icon_rect = view.icon_rect(app, slot);
        let muted = item.display_warning() || app.presentation.hidden.contains(&item.target);
        if let Some(icon) = app.icons.get(&item.target) {
            front.blend_image(&icon, icon_rect, viewport, muted)?;
        } else {
            front.fill(
                icon_rect.intersection(viewport),
                if muted {
                    color(140, 140, 140, 220)
                } else {
                    color(111, 205, 221, 255)
                },
            );
        }
        let mut name = app.item_label(index).unwrap_or_default();
        if app.presentation.hidden.contains(&item.target) {
            name = format!("◌ {name}");
        }
        let mut name_rect = view.label_rect(app, slot);
        {
            if app.presentation.view == ViewMode::Details && app.presentation.dock.is_none() {
                let size_width = view.px(82).min(bounds.width / 4);
                let time_width = view.px(144).min(bounds.width / 3);
                name_rect.width = (name_rect.width - size_width - time_width).max(0);
                front.label(
                    &size_label(item),
                    Rect {
                        x: bounds.x + bounds.width - size_width - time_width,
                        width: size_width,
                        ..name_rect
                    },
                    ink,
                )?;
                front.label(
                    &modified_label(item.metadata.modified_ms),
                    Rect {
                        x: bounds.x + bounds.width - time_width,
                        width: time_width,
                        ..name_rect
                    },
                    ink,
                )?;
            }
            if name_rect.height > 0 {
                front.item_label(
                    &name,
                    name_rect,
                    ink,
                    app.presentation.dock.is_none() && app.presentation.view.grid(),
                )?;
            }
        }
    }
    Ok(())
}
fn size_label(item: &Item) -> String {
    let Some(bytes) = item.metadata.size_bytes else {
        return "—".into();
    };
    for (divisor, suffix) in [
        (1u64 << 40, "TiB"),
        (1 << 30, "GiB"),
        (1 << 20, "MiB"),
        (1 << 10, "KiB"),
    ] {
        if bytes >= divisor {
            return format!("{:.1} {suffix}", bytes as f64 / divisor as f64);
        }
    }
    format!("{bytes} B")
}
fn modified_label(milliseconds: Option<u64>) -> String {
    let Some(ticks) = milliseconds
        .and_then(|ms| ms.checked_mul(10_000))
        .and_then(|t| t.checked_add(116_444_736_000_000_000))
        .filter(|t| *t < i64::MAX as u64)
    else {
        return "—".into();
    };
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    // SAFETY: all time structures are owned stack values, and null timezone
    // selects the current system zone. Conversion does not read the filesystem.
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&time, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
        {
            return "—".into();
        }
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
        )
    }
}
