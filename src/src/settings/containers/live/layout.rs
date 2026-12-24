use super::*;
use crate::{model::LayoutItem, shelf::Edge};

/// Ask the board for a minimum-size specimen at 96 DPI before fitting it.
/// This includes the real header, corner clearance, label and zoom reserves.
/// Zoom the view out only when the host can't show even this small sample.
pub(super) fn fit(
    items: &[LayoutItem],
    style: Style,
    title: &str,
    bounds: Rect,
    dpi: i32,
    design: Design,
) -> AppResult<(Workspace, Monitor)> {
    let mut workspace = Workspace::default();
    let mut monitor = Monitor {
        id: "sample".into(),
        work: Rect {
            right: 4096,
            bottom: 4096,
            ..Default::default()
        },
        dpi: 96,
    };
    workspace.create(
        style.layout,
        title,
        Placement {
            screen: monitor.id.clone(),
            x: 0,
            // Free docks lift upwards too. Keep the probe away from the
            // virtual screen edge so its lens is measured without clipping.
            y: 1024,
            width: 1,
            height: 1,
        },
    )?;
    workspace.panels[0].style = style;
    let tab = workspace.panels[0].active;
    // Put the travel prints among the first few cells, even in a short list.
    let mut order = (0..ITEMS.len()).collect::<Vec<_>>();
    order.swap(1, 2);
    order.swap(2, 5);
    order.swap(3, 8);
    order.swap(4, 10);
    workspace.move_items(items, &order, Some(tab), 0)?;
    let horizontal = style.layout == Layout::Dock && !style.edge.vertical();
    if horizontal {
        // Reserve a stable envelope across ordinary adjustments. Only the
        // probe, never the displayed sample, uses this minimum magnification.
        workspace.panels[0].style.zoom = style.zoom.max(70);
    }
    let mut probe = Board::new(
        workspace.clone(),
        items,
        std::slice::from_ref(&monitor),
        false,
    );
    workspace.panels[0].style = style;
    let (mut above, mut below) = (8, 8);
    if horizontal {
        probe.set_design(design);
        probe.move_to(probe.frames()[0].slots[0].icon.middle());
        let frame = &probe.frames()[0];
        let lens = frame.lens_footprint(&frame.slots[0]);
        // One line of text, bubble padding, gap and outer breathing room.
        let caption = if style.hover_labels {
            style.font_size * 3 / 2 + 22
        } else {
            8
        };
        if style.edge == Edge::Top {
            below = below.max(lens.bottom - frame.bounds.bottom + caption);
        } else {
            above = above.max(frame.bounds.top - lens.top + caption);
        }
    }
    let frame = &probe.frames()[0];
    let cell = frame.slots[0].bounds;
    let min_width = frame.bounds.right - frame.bounds.left;
    let min_height = frame.bounds.bottom - frame.bounds.top;
    let rail = frame.content.top - frame.bounds.top;
    let row = cell.bottom - cell.top;
    let vertical = style.layout == Layout::Dock && style.edge.vertical();
    let height = match style.layout {
        Layout::List | Layout::Columns | Layout::Details => {
            min_height.max(rail + 2 * row + style.gap + 7)
        }
        Layout::Dock if vertical => min_height.max(rail + 3 * row + 2 * style.gap + 7),
        _ => min_height,
    };
    let dpi = dpi
        .min(bounds.bottom * 96 / (height + above + below))
        .min(bounds.right * 96 / (min_width + 32))
        .max(4);
    monitor.dpi = dpi as u32;
    monitor.work = bounds;
    let (w, h) = (bounds.right * 96 / dpi, bounds.bottom * 96 / dpi);
    let room = w - 32;
    let width = match style.layout {
        Layout::Dock if vertical => min_width,
        Layout::Dock => {
            let stride = cell.right - cell.left + style.gap;
            let count = ((room - 16 + style.gap) / stride).clamp(1, 16);
            min_width.max(16 + count * stride - style.gap)
        }
        // Always keep another row for wheel input, even at minimum icon size.
        Layout::Grid => room
            .min(16 * (style.icon_size + 8 + style.gap))
            .max(min_width),
        Layout::Details => room.max(min_width),
        Layout::List | Layout::Columns => room.min(360).max(min_width),
    };
    let place = &mut workspace.panels[0].placement;
    place.width = width;
    place.height = height;
    place.x = (w - width) / 2;
    place.y = ((h - height) / 2).max(above);
    Ok((workspace, monitor))
}
