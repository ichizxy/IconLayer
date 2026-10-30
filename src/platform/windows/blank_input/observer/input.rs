//! Hook work is metadata and bounded state. Only an approved hidden-desktop
//! right pair is consumed; left/move/wheel/app/injected input is forwarded.
use super::*;
fn limits() -> Limits {
    unsafe {
        Limits {
            millis: GetDoubleClickTime(),
            double_width: GetSystemMetrics(SM_CXDOUBLECLK),
            double_height: GetSystemMetrics(SM_CYDOUBLECLK),
            drag_width: GetSystemMetrics(SM_CXDRAG),
            drag_height: GetSystemMetrics(SM_CYDRAG),
        }
    }
}
fn publish(route: &mut Route, pair: Pair, windows: [usize; 4], explorer: u32, context: bool) {
    if let Ok(mut pending) = route.shared.pending.try_lock() {
        *pending = Some(Gesture {
            pair,
            windows,
            explorer,
            context,
            hidden: route.hidden,
            icons: route.shared.icons,
            activity: route.shared.activity.load(Ordering::Acquire),
        });
        drop(pending);
        (route.notify)();
    }
}
fn right(route: &mut Route, message: u32, point: Point, time: u32) -> bool {
    let event = match message {
        WM_RBUTTONDOWN => Event::Down,
        WM_RBUTTONUP => Event::Up,
        WM_MOUSEMOVE => Event::Move,
        _ => Event::Cancel,
    };
    let mut leaf = None;
    let mut explorer = 0;
    let surface = if route.hidden && matches!(event, Event::Down | Event::Up) {
        scope::basic(point).and_then(|(root, window, pid)| {
            let approved = route
                .shared
                .scope
                .try_lock()
                .is_ok_and(|scope| scope.approved(window));
            if !approved {
                return None;
            }
            leaf = Some(window);
            explorer = pid;
            Some(Surface {
                id: root as u64,
                revision: route.shared.revision.load(Ordering::Acquire),
            })
        })
    } else {
        None
    };
    if matches!(event, Event::Down) {
        route.context_leaf = leaf;
    }
    if matches!(event, Event::Up) && route.context_leaf != leaf {
        route.context.cancel();
    }
    let result = route.context.accept(
        event,
        Sample {
            point,
            time,
            surface,
        },
        limits(),
    );
    if let Some(pair) = result.pair {
        if let Some(window) = leaf {
            publish(route, pair, [window; 4], explorer, true);
        }
    }
    if matches!(event, Event::Up) {
        route.context_leaf = None;
    }
    result.consume
}
fn route(route: &mut Route, message: u32, raw: &MSLLHOOKSTRUCT) -> bool {
    if route.shared.stopped.load(Ordering::Acquire) {
        return false;
    }
    let hidden = route.shared.hidden.load(Ordering::Acquire);
    if hidden != route.hidden {
        route.hidden = hidden;
        route.detector.reset();
        route.windows.clear();
        // Keep the consumed-down obligation through a visibility change.
        route.context.cancel();
    }
    if message == WM_MOUSEMOVE && !route.detector.tracking() && !route.context.tracking() {
        return false;
    }
    if message != WM_MOUSEMOVE {
        route.shared.activity.fetch_add(1, Ordering::AcqRel);
    }
    if raw.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0 {
        route.detector.reset();
        route.context.reset();
        route.context_leaf = None;
        route.windows.clear();
        released(route);
        return false;
    }
    let point = Point {
        x: raw.pt.x,
        y: raw.pt.y,
    };
    let consume = if route.context.tracking()
        || (route.hidden && matches!(message, WM_RBUTTONDOWN | WM_RBUTTONUP))
    {
        right(route, message, point, raw.time)
    } else {
        false
    };
    let kind = match message {
        WM_LBUTTONDOWN => Event::Down,
        WM_LBUTTONUP => Event::Up,
        WM_MOUSEMOVE => Event::Move,
        _ => Event::Cancel,
    };
    let mut leaf = None;
    let mut explorer = 0;
    let surface = if matches!(kind, Event::Down | Event::Up) {
        let modified = [
            VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_RBUTTON, VK_MBUTTON,
        ]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(*key as i32) } < 0);
        if modified {
            None
        } else {
            scope::basic(point).map(|(root, window, pid)| {
                leaf = Some(window);
                explorer = pid;
                Surface {
                    id: root as u64,
                    revision: route.shared.revision.load(Ordering::Acquire),
                }
            })
        }
    } else {
        route.surface
    };
    if let Some(window) = leaf {
        if route.windows.len() == 4 {
            route.windows.pop_front();
        }
        route.windows.push_back((point, window));
    } else if !matches!(kind, Event::Move) {
        route.windows.clear();
    }
    route.surface = surface;
    if let Some(pair) = route.detector.accept(
        kind,
        Sample {
            point,
            time: raw.time,
            surface,
        },
        limits(),
    ) {
        if route.windows.len() == 4
            && route
                .windows
                .iter()
                .zip(pair.points)
                .all(|((p, _), expected)| *p == expected)
        {
            let windows = std::array::from_fn(|i| route.windows[i].1);
            publish(route, pair, windows, explorer, false);
        }
        route.windows.clear();
    }
    released(route);
    consume
}
fn released(route: &Route) {
    let held = route.context.tracking();
    if route.shared.context_held.swap(held, Ordering::AcqRel) && !held {
        (route.notify)(); // Finish a deferred disable after balancing its up.
    }
}
pub(super) unsafe extern "system" fn mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    // SAFETY: Windows provides MSLLHOOKSTRUCT for a nonnegative hook callback;
    // no pointer escapes and its borrow ends before CallNextHookEx.
    let consume = code >= 0
        && data != 0
        && ROUTE.with(|r| {
            r.try_borrow_mut()
                .ok()
                .and_then(|mut route_state| {
                    route_state.as_mut().map(|state| {
                        route(state, message as u32, unsafe {
                            &*(data as *const MSLLHOOKSTRUCT)
                        })
                    })
                })
                .unwrap_or(false)
        });
    if consume {
        return 1;
    }
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}
