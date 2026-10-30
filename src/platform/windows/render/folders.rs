//! A distinct virtual-folder symbol; physical file icons still come from Shell.
use super::*;
#[cfg(test)]
mod checks;
pub(super) fn marker(front: &mut Canvas, app: &BoxSession, view: &BoxView, viewport: Rect) {
    let Some(rect) = app.folder_drop_marker else {
        return;
    };
    let rect = rect.intersection(viewport);
    let thickness = view.px(2).max(1);
    let accent = app.appearance.accent;
    let tint = color(
        u32::from(accent.r),
        u32::from(accent.g),
        u32::from(accent.b),
        240,
    );
    for edge in [
        Rect {
            height: thickness.min(rect.height),
            ..rect
        },
        Rect {
            y: rect.y + (rect.height - thickness).max(0),
            height: thickness.min(rect.height),
            ..rect
        },
        Rect {
            width: thickness.min(rect.width),
            ..rect
        },
        Rect {
            x: rect.x + (rect.width - thickness).max(0),
            width: thickness.min(rect.width),
            ..rect
        },
    ] {
        front.fill(edge.intersection(viewport), tint);
    }
}
pub(super) fn draw(
    front: &mut Canvas,
    app: &BoxSession,
    view: &BoxView,
    viewport: Rect,
    slot: usize,
    folder: &crate::domain::folders::FolderLink,
    ink: u32,
) -> AppResult<()> {
    let rect = view.icon_rect(app, slot);
    let tab = Rect {
        x: rect.x,
        y: rect.y + rect.height / 8,
        width: rect.width / 2,
        height: (rect.height / 4).max(1),
    };
    let body = Rect {
        x: rect.x,
        y: rect.y + rect.height / 4,
        width: rect.width,
        height: (rect.height * 5 / 8).max(1),
    };
    front.fill(
        tab.intersection(viewport),
        if folder.hidden {
            color(130, 130, 130, 220)
        } else {
            color(217, 155, 44, 255)
        },
    );
    front.fill(
        body.intersection(viewport),
        if folder.hidden {
            color(165, 165, 165, 220)
        } else {
            color(244, 190, 65, 255)
        },
    );
    let name = folder.hidden.then(|| format!("◌ {}", folder.name));
    front.item_label(
        name.as_deref().unwrap_or(&folder.name),
        view.label_rect(app, slot),
        ink,
        app.presentation.dock.is_none() && app.presentation.view.grid(),
    )
}
