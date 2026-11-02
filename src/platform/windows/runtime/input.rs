use super::*;
mod clicks;
mod keys;
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;

pub(super) fn selection(state: &State) -> Result<workspace::Selection, String> {
    let targets = state
        .app
        .selected
        .iter()
        .filter_map(|i| state.app.items.get(*i))
        .map(|i| i.target.clone())
        .collect();
    match &state.workspace {
        Some(port) => port.selection(state.group_id, targets),
        None => Ok(workspace::Selection {
            targets,
            classification_only: false,
        }),
    }
}

pub(super) unsafe fn handle(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    cell: &RefCell<State>,
) -> LRESULT {
    unsafe {
        let x = (l as u16 as i16) as i32;
        let y = ((l >> 16) as u16 as i16) as i32;
        if message == WM_KEYDOWN && super::preview_layout::key(window, w, l, cell) {
            return 0;
        }
        if message == WM_KEYDOWN
            && w == b'Z' as usize
            && GetKeyState(VK_CONTROL as i32) < 0
            && GetKeyState(VK_MENU as i32) >= 0
            && GetKeyState(VK_SHIFT as i32) >= 0
            && GetFocus() == window
        {
            let port = cell
                .try_borrow()
                .ok()
                .and_then(|state| state.workspace.clone());
            if let Some(port) = port {
                // Finalize an in-progress gesture before queuing undo after its
                // pending layout action; no global Ctrl+Z registration is used.
                SendMessageW(window, WM_CANCELMODE, 0, 0);
                port.finish_selection();
                port.send(workspace::Action::Undo);
                return 0;
            }
        }
        if (message == WM_KEYDOWN || (message == WM_SYSKEYDOWN && w == VK_F10 as usize))
            && keys::handle(window, w, l, cell)
        {
            return 0;
        }
        let _gesture = workspace::history::SelectionGesture::new(cell, message, x, y);
        if matches!(
            message,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
        ) {
            let context = {
                let Ok(state) = cell.try_borrow() else {
                    return 0;
                };
                if message != WM_LBUTTONUP
                    && (!state.shown || !state.view.interactive(&state.app, x, y))
                {
                    return 0;
                }
                let control = w & MK_CONTROL.0 as usize != 0;
                let shift = w & MK_SHIFT.0 as usize != 0;
                let extend = if message == WM_LBUTTONUP {
                    state
                        .pending_item_drag
                        .as_ref()
                        .and_then(|drag| drag.click_only.as_ref())
                        .map(|_| false)
                } else {
                    match (
                        message,
                        state.view.pointer_hit(
                            &state.app,
                            x,
                            y,
                            message == WM_LBUTTONDOWN && GetKeyState(VK_MENU as i32) < 0,
                        ),
                    ) {
                        (WM_LBUTTONDOWN, Hit::Item(index)) => {
                            Some(control || (!shift && state.app.selected.contains(&index)))
                        }
                        (WM_LBUTTONDOWN, Hit::Blank) => Some(control),
                        (WM_LBUTTONDOWN, Hit::Folder(_)) => Some(control),
                        (WM_LBUTTONDBLCLK, Hit::Item(_)) => Some(false),
                        (WM_RBUTTONDOWN | WM_RBUTTONUP, Hit::Item(index)) => {
                            Some(state.app.selected.contains(&index))
                        }
                        _ => None,
                    }
                };
                extend.and_then(|extend| {
                    state
                        .workspace
                        .clone()
                        .map(|port| (port, state.group_id, extend))
                })
            };
            if let Some((port, id, extend)) = context {
                if !port.claim_selection(id, extend) {
                    return 0;
                }
            }
        }
        if matches!(message, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
            // Only an explicit click focuses our input surface. SetFocus may
            // notify other windows synchronously, so no State borrow is held.
            SetFocus(window);
            let port = cell
                .try_borrow()
                .ok()
                .and_then(|state| state.workspace.clone());
            if let Some(port) = port {
                port.raise_boxes();
            }
        }
        let Ok(mut state) = cell.try_borrow_mut() else {
            return DefWindowProcW(window, message, w, l);
        };
        if clicks::handle(window, &mut state, message, w, x, y) {
            return 0;
        }
        match message {
            WM_KEYDOWN if w == VK_ESCAPE as usize && state.has_gesture() => {
                state.cancel_gesture();
                state.schedule_save();
                state.redraw();
                return 0;
            }
            WM_ERASEBKGND if state.region_input => return 1,
            WM_PAINT if state.region_input => {
                // No redirection surface and no GDI paint: visual content lives
                // exclusively on the transparent layered sibling below us.
                let mut paint: windows_sys::Win32::Graphics::Gdi::PAINTSTRUCT = zeroed();
                windows_sys::Win32::Graphics::Gdi::BeginPaint(window, &mut paint);
                windows_sys::Win32::Graphics::Gdi::EndPaint(window, &paint);
                return 0;
            }
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
            WM_KEYDOWN
                if w == VK_ESCAPE as usize
                    && state.app.folder_parent.is_some()
                    && state.drag.is_none()
                    && state.pending_item_drag.is_none()
                    && state.marquee.is_none() =>
            {
                if let Some(port) = &state.workspace {
                    port.send(workspace::Action::CloseFolder(state.group_id));
                }
                return 0;
            }
            WM_CHAR if matches!(w, 1 | 3 | 25 | 26 | 32) => return 0,
            WM_MOUSEMOVE if state.pending_folder.is_some() => {
                let press = state.pending_folder.as_mut().unwrap();
                press.dragged |= (i64::from(x) - i64::from(press.start.0)).abs()
                    >= i64::from(GetSystemMetrics(SM_CXDRAG))
                    || (i64::from(y) - i64::from(press.start.1)).abs()
                        >= i64::from(GetSystemMetrics(SM_CYDRAG));
                if press.dragged {
                    let id = state.pending_folder.take().unwrap().id;
                    if let Some(tip) = &mut state.tooltip {
                        tip.clear();
                    }
                    drop(state);
                    ReleaseCapture();
                    // Queued/orphaned move messages after release must not start
                    // an interactive drag (also keeps message-only probes inert).
                    if GetAsyncKeyState(VK_LBUTTON as i32) < 0 {
                        super::folder_drag::start(cell, id);
                    }
                }
                return 0;
            }
            WM_SETFOCUS => {
                state.app.keyboard_active = true;
                state.redraw();
                return 0;
            }
            WM_KILLFOCUS => {
                state.app.keyboard_active = false;
                state.cancel_gesture();
                state.schedule_save();
                state.redraw();
                return 0;
            }
            WM_MOUSEMOVE if state.free_move.is_some() => {
                let drag = state.free_move.take().unwrap();
                if !state.view.viewport(&state.app).contains(x, y) {
                    crate::ui::free_move::FreeMove::cancel(&mut state.app);
                    state.pending_item_drag = state.free_source.take();
                    state.redraw();
                    // Hand off to the existing OLE path only after leaving the
                    // content. Metadata preview is discarded before Shell sees it.
                    PostMessageW(window, WM_MOUSEMOVE, w, l);
                } else {
                    let view = BoxView {
                        scale: state.view.scale,
                    };
                    if drag.update(&mut state.app, &view, (x, y)) {
                        state.free_move = Some(drag);
                    } else {
                        state.free_source = None;
                        ReleaseCapture();
                    }
                    state.redraw();
                }
                return 0;
            }
            WM_MOUSEMOVE if state.pending_item_drag.is_some() => {
                let pending = state.pending_item_drag.as_ref().unwrap();
                if (x - pending.start.0).abs() >= GetSystemMetrics(SM_CXDRAG)
                    || (y - pending.start.1).abs() >= GetSystemMetrics(SM_CYDRAG)
                {
                    if state.view.viewport(&state.app).contains(x, y) {
                        let targets = pending.targets.clone();
                        let start = pending.start;
                        let view = BoxView {
                            scale: state.view.scale,
                        };
                        if let Some(drag) = crate::ui::free_move::FreeMove::begin(
                            &mut state.app,
                            &view,
                            &targets,
                            start,
                        ) {
                            drag.update(&mut state.app, &view, (x, y));
                            state.free_move = Some(drag);
                            state.free_source = state.pending_item_drag.take();
                            state.redraw();
                            return 0;
                        }
                    }
                    let pending = state.pending_item_drag.take().unwrap();
                    if let Some(tip) = &mut state.tooltip {
                        tip.clear();
                    }
                    let weak = state.weak.clone();
                    let source_window = state.front;
                    let lease = state.drop_registration.as_ref().map(|r| r.lease());
                    let port = state.workspace.clone();
                    let reorder_group = pending
                        .targets
                        .iter()
                        .all(|target| state.app.items.iter().any(|item| &item.target == target))
                        .then_some(state.group_id);
                    // OLE pumps a nested message loop. Release every RefCell borrow
                    // before another box synchronously commits a mapping drop.
                    drop(state);
                    if let Some(port) = &port {
                        port.finish_selection();
                    }
                    let _source = port
                        .as_ref()
                        .map(|port| port.begin_drag_from(reorder_group, pending.targets.clone()));
                    ReleaseCapture();
                    let receivers = port
                        .as_ref()
                        .filter(|port| port.native_desktop_drag())
                        .map(desktop_drop::DesktopTargets::new)
                        .transpose();
                    let result = receivers.map_err(|e| e.to_string()).and_then(|_receivers| {
                        ole::drag(&pending.targets, move || {
                            lease.as_ref().is_none_or(|r| r.valid())
                                && weak.upgrade().is_some_and(|cell| {
                                    cell.try_borrow().is_ok_and(|state| {
                                        state.shown
                                            && state.front == source_window
                                            && state.owns_surface(state.front)
                                    })
                                })
                        })
                    });
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        state.app.status = result.unwrap_or_else(|e| format!("拖放失败：{e}"));
                        state.redraw();
                    }
                }
                return 0;
            }
            WM_MOUSEMOVE if state.drag.is_some() => {
                super::layout_drag::update(&mut state);
                return 0;
            }
            WM_MOUSEMOVE if state.marquee.is_some() => {
                let marquee = state.marquee.take().unwrap();
                let view = BoxView {
                    scale: state.view.scale,
                };
                marquee.update(&view, &mut state.app, x, y);
                state.marquee = Some(marquee);
                state.redraw();
                return 0;
            }
            WM_MOUSEMOVE => {
                if !state.scroll_motion.active() {
                    state.update_dock_hover(Some((x, y)));
                }
                if state.scroll_motion.active() || state.dock_motion.active() {
                    if let Some(tooltip) = &mut state.tooltip {
                        tooltip.clear();
                    }
                    return 0;
                }
                let hover = match state.view.hit(&state.app, x, y) {
                    Hit::Item(_) | Hit::Folder(_)
                        if state
                            .app
                            .presentation
                            .dock
                            .as_ref()
                            .is_some_and(|d| !d.options.tooltips) =>
                    {
                        None
                    }
                    Hit::Title if state.app.presentation.dock.is_some() => Some((
                        format!("{}\n{}", state.app.title, state.app.status),
                        if state
                            .app
                            .presentation
                            .dock
                            .as_ref()
                            .unwrap()
                            .options
                            .vertical()
                        {
                            Rect {
                                x: 0,
                                y: 0,
                                width: state.app.layout.rect.width,
                                height: state.view.px(30),
                            }
                        } else {
                            Rect {
                                x: 0,
                                y: 0,
                                width: state.view.px(30),
                                height: state.view.height(&state.app),
                            }
                        },
                    )),
                    Hit::Item(index) => state.app.full_name(index).map(|text| {
                        (
                            text,
                            state
                                .view
                                .item_rect(&state.app, index - state.view.first_index(&state.app)),
                        )
                    }),
                    Hit::Folder(id) => state.app.folder_index(id).and_then(|index| {
                        state.app.full_name(index).map(|text| {
                            (
                                text,
                                state.view.item_rect(
                                    &state.app,
                                    index - state.view.first_index(&state.app),
                                ),
                            )
                        })
                    }),
                    Hit::Status => Some((
                        state.app.status.clone(),
                        Rect {
                            x: 0,
                            y: state.view.height(&state.app) - state.view.px(28),
                            width: state.app.layout.rect.width,
                            height: state.view.px(28),
                        },
                    )),
                    Hit::Close => Some((
                        if state.workspace.is_some() {
                            "解散盒子（需确认，保留真实文件）"
                        } else {
                            "退出原型／预览"
                        }
                        .to_owned(),
                        Rect {
                            x: state.app.layout.rect.width - state.view.px(36),
                            y: state.view.px(6),
                            width: state.view.px(30),
                            height: state.view.px(34),
                        },
                    )),
                    _ => None,
                };
                if let Some(tooltip) = &mut state.tooltip {
                    if let Some((text, rect)) = hover {
                        tooltip.show_for(&text, rect);
                    } else {
                        tooltip.clear();
                    }
                }
                return 0;
            }
            WM_MOUSELEAVE => {
                state.update_dock_hover(None);
                if let Some(tip) = &mut state.tooltip {
                    tip.clear();
                }
                return 0;
            }
            WM_MOUSEWHEEL => {
                if !state.shown
                    || state.app.layout.collapsed
                    || state.drag.is_some()
                    || state.marquee.is_some()
                {
                    state.stop_scroll();
                    return 0;
                }
                let amount = (w >> 16) as u16 as i16;
                if amount != 0 {
                    state.clear_dock_hover();
                }
                if w & MK_CONTROL.0 as usize != 0 && amount != 0 {
                    state.stop_scroll();
                    if let Some(dock) = &state.app.presentation.dock {
                        let mut options = dock.options.clone();
                        options.icon_size = if amount > 0 {
                            (options.icon_size + 8).min(160)
                        } else {
                            options.icon_size.saturating_sub(8).max(16)
                        };
                        if let Some(port) = &state.workspace {
                            port.send(workspace::Action::ConfigureDock(
                                state.group_id,
                                Some(options),
                            ));
                        }
                        return 0;
                    }
                    let mode = state.app.presentation.view.step(amount > 0);
                    if let Some(port) = &state.workspace {
                        port.send(workspace::Action::Display(
                            state.group_id,
                            crate::application::workspace::DisplayEdit::View(mode),
                        ));
                    } else {
                        state.app.presentation.view = mode;
                        state.app.set_scroll_position(0.0);
                        state.update_display(false);
                        state.schedule_save();
                        state.redraw();
                    }
                    return 0;
                }
                let max = state.view.maximum_scroll(&state.app);
                let current = state.app.scroll_position();
                if state.scroll_motion.wheel(current, max, amount) {
                    if let Some(tooltip) = &mut state.tooltip {
                        tooltip.clear();
                    }
                    // Repeated wheel input changes the target, not the clock.
                    if state.scroll_clock.is_none() {
                        state.start_scroll_clock();
                    }
                } else {
                    state.stop_scroll();
                }
                return 0;
            }
            FRAME_READY => {
                if !state
                    .scroll_clock
                    .as_ref()
                    .is_some_and(|clock| clock.accepts(w))
                {
                    return 0;
                }
                if l != 0 {
                    state.app.status = "动画时钟中断".into();
                    state.advance_scroll(std::time::Duration::from_secs(3));
                    return 0;
                }
                if !state.shown || state.app.layout.collapsed {
                    state.stop_scroll();
                } else if let Some(previous) = state.scroll_tick {
                    let now = std::time::Instant::now();
                    state.scroll_tick = Some(now);
                    state.advance_scroll(now.duration_since(previous));
                }
                if let Some(clock) = &state.scroll_clock {
                    clock.acknowledge();
                }
                return 0;
            }
            WM_RBUTTONDOWN => {
                state.stop_scroll();
                if let Hit::Item(index) = state.view.hit(&state.app, x, y) {
                    if !state.app.selected.contains(&index) {
                        state.app.select(index, false);
                        state.redraw();
                    }
                }
                return 0;
            }
            WM_RBUTTONUP => {
                drop(state);
                return super::context_menu::show(window, cell, x, y);
            }
            _ => {}
        }
        DefWindowProcW(window, message, w, l)
    }
}
