//! Click/selection/activation and capture completion, on the owning UI thread.
use super::*;
pub(super) unsafe fn handle(
    window: HWND,
    state: &mut State,
    message: u32,
    w: WPARAM,
    x: i32,
    y: i32,
) -> bool {
    unsafe {
        match message {
            WM_LBUTTONDBLCLK if !state.app.synthetic => {
                if state.view.titleless(&state.app) && GetKeyState(VK_MENU as i32) < 0 {
                    return true;
                }
                state.stop_scroll();
                if state.view.hit(&state.app, x, y) == Hit::Title {
                    if let Some(port) = &state.workspace {
                        port.send(workspace::Action::Rename(state.group_id));
                    }
                    return true;
                }
                if let Hit::Item(index) = state.view.hit(&state.app, x, y) {
                    if state
                        .app
                        .presentation
                        .dock
                        .as_ref()
                        .is_some_and(|d| d.options.single_click)
                    {
                        return true;
                    }
                    if let Some(item) = state.app.items.get(index) {
                        let path = item.target.clone();
                        let result = state
                            .shell
                            .as_ref()
                            .ok_or_else(|| "Shell 服务不可用".to_string())
                            .and_then(|shell| shell.open(path));
                        if let Err(error) = result {
                            state.app.status = error;
                            state.redraw();
                        }
                    }
                }
                if let Hit::Folder(id) = state.view.hit(&state.app, x, y) {
                    if state
                        .app
                        .presentation
                        .dock
                        .as_ref()
                        .is_none_or(|d| !d.options.single_click)
                    {
                        super::folders::open(state, id);
                    }
                }
                true
            }

            WM_LBUTTONDOWN => {
                state.stop_scroll();
                for surface in
                    if state.app.presentation.desktop.is_some() || state.workspace.is_some() {
                        Vec::new()
                    } else {
                        vec![state.back, state.front]
                    }
                {
                    SetWindowPos(
                        surface,
                        HWND_TOP,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                match state
                    .view
                    .pointer_hit(&state.app, x, y, GetKeyState(VK_MENU as i32) < 0)
                {
                    Hit::Title | Hit::Resize => {
                        if state.app.presentation.locked {
                            return true;
                        }
                        if let Some(tooltip) = &mut state.tooltip {
                            tooltip.clear();
                        }
                        let mut start: POINT = zeroed();
                        GetCursorPos(&mut start);
                        state.drag = Some(Drag {
                            start,
                            rect: state.app.layout.rect,
                            edges: if state.view.hit(&state.app, x, y) == Hit::Resize {
                                if let Some(dock) = &state.app.presentation.dock {
                                    if dock.options.vertical() {
                                        (
                                            false,
                                            false,
                                            y >= state.view.height(&state.app) - state.view.px(6),
                                            y < state.view.px(6),
                                        )
                                    } else {
                                        (
                                            x < state.view.px(6),
                                            x >= state.app.layout.rect.width - state.view.px(6),
                                            false,
                                            false,
                                        )
                                    }
                                } else {
                                    (
                                        x < state.view.px(6),
                                        x >= state.app.layout.rect.width - state.view.px(6),
                                        y >= state.view.height(&state.app) - state.view.px(6)
                                            && !state.app.layout.collapsed,
                                        y < state.view.px(6) && !state.app.layout.collapsed,
                                    )
                                }
                            } else {
                                (false, false, false, false)
                            },
                        });
                        SetCapture(window);
                    }
                    Hit::Collapse => {
                        if let Some(tooltip) = &mut state.tooltip {
                            tooltip.clear();
                        }
                        state.app.layout.collapsed = !state.app.layout.collapsed;
                        state.schedule_save();
                        state.redraw();
                    }
                    Hit::Close => {
                        if let Some(port) = &state.workspace {
                            port.send(workspace::Action::Remove(state.group_id));
                        } else {
                            PostMessageW(state.controller, WM_CLOSE, 0, 0);
                        }
                    }
                    Hit::Item(index) => {
                        let control = w & MK_CONTROL.0 as usize != 0;
                        let shift = w & MK_SHIFT.0 as usize != 0;
                        let already_selected = state.app.selected.contains(&index);
                        if shift {
                            state.app.select_range(index, control);
                        } else if state.app.synthetic || control || !already_selected {
                            state.app.select(index, control);
                        }
                        if !state.app.synthetic && state.app.selected.contains(&index) {
                            let targets = match selection(state) {
                                Ok(selection) => selection.targets,
                                Err(error) => {
                                    state.app.status = error;
                                    state.redraw();
                                    return true;
                                }
                            };
                            state.pending_item_drag = Some(drag_drop::PendingDrag {
                                activate: !control && !shift,
                                start: (x, y),
                                targets,
                                click_only: (already_selected && !control && !shift)
                                    .then(|| state.app.items[index].target.clone()),
                            });
                            SetCapture(window);
                        }
                        state.redraw();
                    }
                    Hit::Folder(id) => {
                        if w & (MK_CONTROL | MK_SHIFT).0 as usize != 0 {
                            return true;
                        }
                        state.app.selected.clear();
                        state.app.selection_anchor = None;
                        state.pending_folder = Some(super::folders::Press {
                            id,
                            start: (x, y),
                            dragged: false,
                        });
                        SetCapture(window);
                    }
                    Hit::Blank => {
                        let extend = w & MK_CONTROL.0 as usize != 0;
                        let baseline = if extend {
                            state.app.selected.clone()
                        } else {
                            state.app.selected.clear();
                            state.app.selection_anchor = None;
                            Vec::new()
                        };
                        state.marquee = Some(Marquee {
                            origin: (x, y),
                            baseline,
                        });
                        SetCapture(window);
                        state.redraw();
                    }
                    Hit::Outside | Hit::Status => {}
                }
                true
            }

            WM_LBUTTONUP => {
                if let Some(drag) = state.free_move.take() {
                    state.free_source = None;
                    if let Some(edit) = drag.finish(&mut state.app, &state.view) {
                        if let Some(port) = &state.workspace {
                            port.send(workspace::Action::Display(state.group_id, edit));
                        } else {
                            match edit {
                                crate::application::workspace::DisplayEdit::Place {
                                    positions,
                                    ..
                                } => {
                                    if let Err(error) = state.app.presentation.free.place(positions)
                                    {
                                        state.app.status = error;
                                    }
                                }
                                crate::application::workspace::DisplayEdit::DesktopPositions {
                                    positions,
                                    ..
                                } => {
                                    state.app.presentation.desktop =
                                        Some(crate::domain::desktop_surface::DesktopSurface {
                                            positions,
                                        });
                                }
                                _ => {}
                            }
                        }
                    }
                }
                if let Some(press) = state.pending_folder.take() {
                    if !press.dragged
                        && state.view.hit(&state.app, x, y) == Hit::Folder(press.id)
                        && w & (MK_CONTROL | MK_SHIFT).0 as usize == 0
                        && state
                            .app
                            .presentation
                            .dock
                            .as_ref()
                            .is_some_and(|d| d.options.single_click)
                    {
                        super::folders::open(state, press.id);
                    }
                }
                if let Some(pending) = state.pending_item_drag.take() {
                    if pending.activate
                        && state
                            .app
                            .presentation
                            .dock
                            .as_ref()
                            .is_some_and(|d| d.options.single_click)
                        && w & (MK_CONTROL | MK_SHIFT).0 as usize == 0
                    {
                        if let Hit::Item(index) = state.view.hit(&state.app, x, y) {
                            if let Some(item) = state.app.items.get(index) {
                                if pending.targets.contains(&item.target) {
                                    let result = state
                                        .shell
                                        .as_ref()
                                        .ok_or_else(|| "Shell 服务不可用".to_string())
                                        .and_then(|s| s.open(item.target.clone()));
                                    if let Err(error) = result {
                                        state.app.status = error;
                                    }
                                }
                            }
                        }
                    }
                    if let Some(path) = pending.click_only {
                        if let Some(index) =
                            state.app.items.iter().position(|item| item.target == path)
                        {
                            state.app.select(index, false);
                        }
                    }
                }
                if let Some(drag) = state.drag.take() {
                    let bypass = GetKeyState(VK_MENU as i32) < 0;
                    super::layout_drag::finish(state, &drag, bypass);
                }
                state.marquee = None;
                state.app.selection_box = None;
                ReleaseCapture();
                state.update_display(false);
                state.app.layout.recover(&desktop::monitors());
                state.schedule_save();
                state.redraw();
                state.update_dock_hover(Some((x, y)));
                true
            }

            WM_CAPTURECHANGED => {
                let free_preview = state.app.free_preview.is_some();
                state.cancel_free_move();
                state.pending_folder = None;
                state.pending_item_drag = None;
                state.drag = None;
                state.marquee = None;
                let redraw = state.app.selection_box.take().is_some() || free_preview;
                state.schedule_save();
                if redraw {
                    state.redraw();
                }
                true
            }
            WM_CANCELMODE => {
                state.cancel_free_move();
                state.pending_folder = None;
                state.pending_item_drag = None;
                state.drag = None;
                state.marquee = None;
                state.app.selection_box = None;
                ReleaseCapture();
                state.schedule_save();
                state.redraw();
                true
            }

            _ => false,
        }
    }
}
