//! Read-only observation of an existing workspace. No state pointers cross the
//! process boundary and no command/visibility/configuration messages are sent.
use super::{desktop, instance, wide};
use serde_json::{Value, json};
use std::{
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        UI::{
            HiDpi::*,
            Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect},
            WindowsAndMessaging::*,
        },
    },
    core::BOOL,
};

struct Observation {
    process_id: u32,
    desktop_host: HWND,
    surfaces: Vec<Value>,
}

fn process_id(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: borrowed/stale HWND is validated by Windows; output is local.
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    pid
}

fn rectangle(window: HWND) -> Option<Value> {
    let mut rect: RECT = unsafe { zeroed() };
    // SAFETY: read-only query with a live stack output buffer.
    (unsafe { GetWindowRect(window, &mut rect) } != 0).then(|| {
        json!({
            "x":rect.left,"y":rect.top,"width":rect.right-rect.left,"height":rect.bottom-rect.top
        })
    })
}

unsafe extern "system" fn child(window: HWND, data: LPARAM) -> BOOL {
    // SAFETY: EnumWindows/EnumChildWindows run synchronously; the caller retains
    // the exclusive Observation until both enumerations return. No raw state read.
    let observation = unsafe { &mut *(data as *mut Observation) };
    if process_id(window) != observation.process_id {
        return 1;
    }
    let mut class = [0u16; 128];
    let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    if String::from_utf16_lossy(&class[..length.max(0) as usize]) != instance::CLASS {
        return 1;
    }
    let extended = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    let parent = unsafe { GetParent(window) };
    observation.surfaces.push(json!({
        "window":window as usize,
        "kind":if extended & WS_EX_LAYERED != 0 { "visual" } else { "input" },
        "parent":parent as usize,"parent_process_id":process_id(parent),
        "on_current_desktop_host":parent == observation.desktop_host,
        "visible":unsafe { IsWindowVisible(window) != 0 },
        "topmost":extended & WS_EX_TOPMOST != 0,
        "rect":rectangle(window),
        "dpi":unsafe { GetDpiForWindow(window) },
    }));
    1
}

unsafe extern "system" fn top(window: HWND, data: LPARAM) -> BOOL {
    // SAFETY: same synchronous observation buffer as child. Enumerating children
    // also finds surfaces accidentally left on an obsolete desktop host.
    unsafe {
        child(window, data);
        EnumChildWindows(window, Some(child), data);
    }
    1
}

pub(super) fn snapshot() -> Value {
    // SAFETY: per-thread context affects only the physical-coordinate queries;
    // this diagnostic process never alters the running application's DPI context.
    unsafe {
        let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let host = desktop::find_host();
        let controller = FindWindowW(
            wide("DesktopOrganizer.Workspace.Controller.v1").as_ptr(),
            wide(instance::CONTROLLER).as_ptr(),
        );
        let pid = process_id(controller);
        let mut observation = Observation {
            process_id: pid,
            desktop_host: host.map_or(null_mut(), |host| host.parent),
            surfaces: Vec::new(),
        };
        let mut responsive = false;
        let mut enumeration_ok = None;
        let mut tray_result = None;
        let mut tray_rect = None;
        if pid != 0 {
            enumeration_ok =
                Some(EnumWindows(Some(top), &mut observation as *mut _ as LPARAM) != 0);
            let mut reply = 0;
            responsive = SendMessageTimeoutW(
                controller,
                WM_NULL,
                0,
                0,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                250,
                &mut reply,
            ) != 0;
            if host.is_some() {
                let mut identifier: NOTIFYICONIDENTIFIER = zeroed();
                identifier.cbSize = size_of::<NOTIFYICONIDENTIFIER>() as u32;
                identifier.hWnd = controller;
                identifier.uID = 1;
                let mut rect: RECT = zeroed();
                let result = Shell_NotifyIconGetRect(&identifier, &mut rect);
                tray_result = Some(result);
                if result >= 0 {
                    tray_rect = Some(
                        json!({"x":rect.left,"y":rect.top,"width":rect.right-rect.left,"height":rect.bottom-rect.top}),
                    );
                }
            }
        }
        let output = json!({
            "mode":"read-only observation; input and visual compatibility require manual confirmation",
            "running":pid != 0,"controller":controller as usize,"process_id":pid,
            "controller_responding":responsive,
            "enumeration_ok":enumeration_ok,
            "desktop_host":host.map(|host| host.parent as usize),
            "desktop_process_id":host.map(|host| process_id(host.parent)),
            "icons_visible":host.map(|host| IsWindowVisible(host.icons) != 0),
            "icons_own_visible_style":host.map(|host| GetWindowLongPtrW(host.icons,GWL_STYLE) as u32 & WS_VISIBLE != 0),
            "tray_query_hresult":tray_result,"tray_rect":tray_rect,
            "surfaces":observation.surfaces,
        });
        if !previous.is_null() {
            SetThreadDpiAwarenessContext(previous);
        }
        output
    }
}
