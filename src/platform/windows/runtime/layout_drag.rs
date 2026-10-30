use super::*;
use crate::domain::layout_snap::{GridStep, SnapEnvironment, SnapMode};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;

pub(super) fn update(state: &mut State) {
    let mut point = POINT::default();
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return;
    }
    let Some(drag) = state.drag.as_ref() else {
        return;
    };
    let dx = point.x.saturating_sub(drag.start.x);
    let dy = point.y.saturating_sub(drag.start.y);
    let rect = drag.rect;
    let (left, right, bottom, top) = drag.edges;
    let (minimum_width, minimum_height) = state.view.minimum_size(&state.app);
    if left || right || bottom || top {
        if left {
            let width = rect
                .width
                .saturating_sub(dx)
                .clamp(minimum_width.min(2400), 2400);
            state.app.layout.rect.x = rect.x.saturating_add(rect.width - width);
            state.app.layout.rect.width = width;
        }
        if right {
            state.app.layout.rect.width = rect
                .width
                .saturating_add(dx)
                .clamp(minimum_width.min(2400), 2400);
        }
        if bottom {
            state.app.layout.rect.height = rect
                .height
                .saturating_add(dy)
                .clamp(minimum_height.min(2000), 2000);
        }
        if top {
            let height = rect
                .height
                .saturating_sub(dy)
                .clamp(minimum_height.min(2000), 2000);
            state.app.layout.rect.y = rect.y.saturating_add(rect.height - height);
            state.app.layout.rect.height = height;
        }
    } else {
        state.app.layout.rect.x = rect.x.saturating_add(dx);
        state.app.layout.rect.y = rect.y.saturating_add(dy);
        // The compositor already owns the pixels. Translate both sibling
        // surfaces in one window batch; local hit geometry stays unchanged.
        // No text rasterization, bitmap allocation or icon request on a move.
        if let Err(error) = translate(state) {
            state.error = Some(error.to_string());
            state.redraw();
        }
        return;
    }
    state.redraw();
}

pub(super) fn translate(state: &State) -> AppResult<()> {
    if !state.shown || !state.owns_surface(state.front) || !state.owns_surface(state.back) {
        return Err("移动时绘制表面已失效".into());
    }
    // SAFETY: both windows are owned on this UI thread. Convert screen layout
    // to each actual parent before applying; no Explorer state is modified.
    unsafe {
        let mut batch = BeginDeferWindowPos(2);
        if batch.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        for window in [state.back, state.front] {
            let mut point = POINT {
                x: state.app.layout.rect.x,
                y: state.app.layout.rect.y,
            };
            let parent = GetParent(window);
            if !parent.is_null() && ScreenToClient(parent, &mut point) == 0 {
                EndDeferWindowPos(batch);
                return Err(std::io::Error::last_os_error().into());
            }
            batch = DeferWindowPos(
                batch,
                window,
                null_mut(),
                point.x,
                point.y,
                0,
                0,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE,
            );
            if batch.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        if EndDeferWindowPos(batch) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}

pub(super) fn finish(state: &mut State, drag: &Drag, bypass: bool) {
    let options = state.app.presentation.snapping;
    if bypass || state.app.presentation.locked || (!options.edges && options.grid == GridStep::Off)
    {
        return;
    }
    let mut rect = state.app.layout.rect;
    rect.height = state.view.height(&state.app);
    let monitors = desktop::monitors();
    let Some(monitor) = monitors.iter().max_by_key(|m| {
        let area = rect.intersection(m.work);
        i64::from(area.width) * i64::from(area.height)
    }) else {
        return;
    };
    let (left, right, bottom, top) = drag.edges;
    let mode = if left || right || top || bottom {
        SnapMode::Resize {
            left,
            right,
            top: top && !state.app.layout.collapsed,
            bottom: bottom && !state.app.layout.collapsed,
        }
    } else {
        SnapMode::Move
    };
    let neighbors = state
        .workspace
        .as_ref()
        .map(|p| p.layout_neighbors(state.group_id))
        .unwrap_or_default();
    let snapped = options.apply(
        rect,
        mode,
        SnapEnvironment {
            work: monitor.work,
            dpi: monitor.dpi,
            neighbors: &neighbors,
            minimum: state.view.minimum_size(&state.app),
            maximum: (2400, 2000),
        },
    );
    state.app.layout.rect.x = snapped.x;
    state.app.layout.rect.y = snapped.y;
    state.app.layout.rect.width = snapped.width;
    if !state.app.layout.collapsed {
        state.app.layout.rect.height = snapped.height;
    }
    state.app.layout.monitor.clone_from(&monitor.name);
}
