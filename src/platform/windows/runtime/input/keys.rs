use super::*;
use crate::ui::navigation::Direction;

pub(super) unsafe fn handle(
    window: HWND,
    key: usize,
    flags: LPARAM,
    cell: &RefCell<State>,
) -> bool {
    unsafe {
        if GetFocus() != window || GetKeyState(VK_MENU as i32) < 0 {
            return false;
        }
        let control = GetKeyState(VK_CONTROL as i32) < 0;
        let shift = GetKeyState(VK_SHIFT as i32) < 0;
        let open = key == VK_RETURN as usize && !control && !shift;
        let rename = key == VK_F2 as usize && !control && !shift;
        let menu = !control && (key == VK_APPS as usize || (key == VK_F10 as usize && shift));
        let direction = match key as u16 {
            VK_LEFT => Some(Direction::Left),
            VK_RIGHT => Some(Direction::Right),
            VK_UP => Some(Direction::Up),
            VK_DOWN => Some(Direction::Down),
            VK_HOME => Some(Direction::Home),
            VK_END => Some(Direction::End),
            VK_PRIOR => Some(Direction::PageUp),
            VK_NEXT => Some(Direction::PageDown),
            _ => None,
        };
        let all = control && key == b'A' as usize;
        let space = key == VK_SPACE as usize;
        if direction.is_none() && !all && !space && !open && !menu && !rename {
            return false;
        }
        let (port, group) = {
            let Ok(state) = cell.try_borrow() else {
                return true;
            };
            if !state.shown
                || (state.app.presentation.desktop.is_some() && !state.app.desktop_preview)
                || state.app.layout.collapsed
                || state.has_gesture()
            {
                return true;
            }
            (state.workspace.clone(), state.group_id)
        };
        if open || menu || rename {
            // Activation is one command per press. Navigation still repeats.
            if flags & (1 << 30) != 0 {
                return true;
            }
            if rename {
                super::super::rename::start(window, cell);
            } else if menu {
                super::super::context_menu::keyboard(window, cell);
            } else if let Ok(mut state) = cell.try_borrow_mut() {
                if !state.app.synthetic {
                    let result = super::selection(&state).and_then(|selection| {
                        if selection.targets.is_empty() {
                            return Ok(());
                        }
                        state
                            .shell
                            .as_ref()
                            .ok_or_else(|| "Shell 服务不可用".to_string())?
                            .open_many(selection.targets)
                    });
                    if let Err(error) = result {
                        state.app.status = error;
                        state.redraw();
                    }
                }
            }
            return true;
        }
        if let Some(port) = &port {
            port.begin_selection();
            if !port.claim_selection(group, control && !all) {
                port.finish_selection();
                return true;
            }
        }
        {
            let Ok(mut state) = cell.try_borrow_mut() else {
                if let Some(port) = &port {
                    port.finish_selection();
                }
                return true;
            };
            state.stop_scroll();
            let index = direction
                .and_then(|d| state.view.navigate(&state.app, d))
                .or_else(|| {
                    state
                        .app
                        .focused
                        .as_ref()
                        .and_then(|t| state.app.items.iter().position(|i| &i.target == t))
                });
            if all {
                state.app.selected = (0..state.app.items.len()).collect();
                if state.app.focused.is_none() {
                    state.app.focused = state.app.items.first().map(|i| i.target.clone());
                }
            } else if let Some(index) = index {
                state.app.navigate_selection(index, control, shift, space);
                let view = BoxView {
                    scale: state.view.scale,
                };
                view.reveal_item(&mut state.app, index);
            }
            state.app.keyboard_active = true;
            state.redraw();
        }
        if let Some(port) = &port {
            port.finish_selection();
        }
        true
    }
}
