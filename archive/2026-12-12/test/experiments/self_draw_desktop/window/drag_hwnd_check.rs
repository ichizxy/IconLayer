//! Run the production WndProc on a real window on an inactive Win32 desktop.
//! The 144-DPI geometry is from the read-only Explorer calibration, not an
//! attempt to replay OLE into Explorer. No global pointer or input injection.
use super::*;
use std::ffi::c_void;
use windows_sys::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
};

type Handle = *mut c_void;

// Test-only declarations avoid enabling new Windows features for the example.
#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(
        name: *const u16,
        device: *const u16,
        mode: Handle,
        flags: u32,
        access: u32,
        security: Handle,
    ) -> Handle;
    fn SetThreadDesktop(desktop: Handle) -> i32;
    fn GetThreadDesktop(thread: u32) -> Handle;
    fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> Handle;
    fn CloseDesktop(desktop: Handle) -> i32;
    fn GetUserObjectInformationW(
        object: Handle,
        index: i32,
        data: Handle,
        bytes: u32,
        needed: *mut u32,
    ) -> i32;
}

struct Desktop(Handle);
impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe { CloseDesktop(self.0) };
    }
}
struct PreviousDesktop(Handle);
impl Drop for PreviousDesktop {
    fn drop(&mut self) {
        unsafe { SetThreadDesktop(self.0) };
    }
}
fn desktop_name(desktop: Handle) -> Result<Vec<u16>> {
    let mut name = [0u16; 260];
    let mut size = 0;
    if desktop.is_null()
        || unsafe {
            GetUserObjectInformationW(desktop, 2, name.as_mut_ptr().cast(), 520, &mut size)
        } == 0
    {
        return Err(windows::core::Error::from_thread().into());
    }
    Ok(name[..usize::try_from(size / 2)?].to_vec())
}

const WORK: RECT = RECT {
    left: 920,
    top: 900,
    right: 1380,
    bottom: 1380,
};
const CLASS: windows::core::PCWSTR = w!("DesktopOrganizer.SelfDrawDesktop.DragCheck.v1");
const BUTTON: usize = 1;
const CTRL: usize = 8;

struct Probe(HWND, Box<Window>);
impl Probe {
    fn new(instance: HINSTANCE) -> Result<Self> {
        const ITEMS: [(Point, bool); 2] = [(A, false), (C, false)];
        let host = Rc::new(ReplayHost::new(&ITEMS));
        let model = Model::new(
            &*host,
            Area {
                work: WORK,
                monitor: WORK,
            },
            144,
        )?;
        Self::with_model(instance, host, model, WORK)
    }
    fn with_model(
        instance: HINSTANCE,
        host: Rc<dyn Host>,
        model: Model,
        work: RECT,
    ) -> Result<Self> {
        let state = Box::new(Window {
            host,
            model: RefCell::new(model),
            busy: Cell::new(false),
            inspect: None,
            transfer: RefCell::new(None),
            target_cache: Default::default(),
            folder_icons: RefCell::new(None),
        });
        let hwnd = unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS,
                w!("Isolated drag replay"),
                WS_POPUP | WS_VISIBLE,
                work.left,
                work.top,
                work.right - work.left,
                work.bottom - work.top,
                None,
                None,
                Some(instance),
                None,
            )?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*state as *const Window as isize);
            SendMessageW(hwnd, WM_SETFOCUS, None, None);
            hwnd
        };
        Ok(Self(hwnd, state))
    }
    fn send(&self, message: u32, flags: usize, screen: Point) -> POINT {
        let mut pt = POINT {
            x: screen.x,
            y: screen.y,
        };
        unsafe {
            assert!(ScreenToClient(self.0, &mut pt).as_bool());
            let packed = (pt.x as u16 as usize) | ((pt.y as u16 as usize) << 16);
            SendMessageW(
                self.0,
                message,
                Some(WPARAM(flags)),
                Some(LPARAM(packed as isize)),
            );
        }
        pt
    }
    fn message(&self, message: u32, flags: usize, screen: Point) -> Value {
        let pt = self.send(message, flags, screen);
        let state = self.1.model.borrow().inspect();
        json!({
            "screen":[screen.x,screen.y], "client":[pt.x,pt.y],
            "selection":state["selected"], "focus":state["focus"],
            "capture":state["captured"], "ghost":state["drag"], "action":state["last_action"],
            "cells": state["items"].as_array().unwrap().iter().map(|item| json!({
                "id":item["id"], "screen":[item["cell"][0].as_i64().unwrap()+i64::from(WORK.left), item["cell"][1].as_i64().unwrap()+i64::from(WORK.top)]
            })).collect::<Vec<_>>(),
        })
    }
}
impl Drop for Probe {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.0);
        }
    }
}

fn on_inactive_desktop(run: impl FnOnce(HINSTANCE) -> Result<()>) -> Result<()> {
    let input = Desktop(unsafe { OpenInputDesktop(0, 0, 1) });
    let old = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    let name: Vec<_> = format!(
        "DesktopOrganizer.DragCheck.{}.{}",
        std::process::id(),
        unsafe { GetCurrentThreadId() },
    )
    .encode_utf16()
    .chain([0])
    .collect();
    let null = std::ptr::null_mut();
    // Deliberately omit DESKTOP_SWITCHDESKTOP; the test desktop stays inactive.
    let isolated =
        Desktop(unsafe { CreateDesktopW(name.as_ptr(), std::ptr::null(), null, 0, 0x00cf, null) });
    let name_input = desktop_name(input.0)?;
    if name_input == desktop_name(isolated.0)? || unsafe { SetThreadDesktop(isolated.0) } == 0 {
        return Err("could not enter a distinct inactive desktop".into());
    }
    let _restore = PreviousDesktop(old);
    let instance = HINSTANCE(unsafe {
        windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null())
    });
    assert!(unsafe {
        !SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null()
    });
    static REGISTER: std::sync::OnceLock<windows::core::Result<()>> = std::sync::OnceLock::new();
    REGISTER
        .get_or_init(|| unsafe {
            if RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            }) == 0
            {
                Err(windows::core::Error::from_thread())
            } else {
                Ok(())
            }
        })
        .clone()?;
    let result = run(instance);
    let current_input = Desktop(unsafe { OpenInputDesktop(0, 0, 1) });
    assert_eq!(desktop_name(current_input.0)?, name_input);
    result
}

fn check(instance: HINSTANCE) -> Result<()> {
    let mut cases = Vec::new();
    let mut measured_dpi = 0;
    for (label, grab, end, last_move, group, right) in [
        ("left-plus65", 8, 65, 65, false, true),
        ("right-plus65", 65, 65, 65, false, true),
        ("left-same-absolute-end", 8, 122, 122, false, true),
        ("left-release-under-half", 8, 57, 57, false, false),
        ("left-release-over-half", 8, 58, 57, false, true),
        ("group-left-plus65", 8, 65, 65, true, true),
    ] {
        let probe = Probe::new(instance)?;
        measured_dpi = unsafe { GetDpiForWindow(probe.0.0) };
        let mut origin = POINT::default();
        assert!(unsafe { ClientToScreen(probe.0, &mut origin) }.as_bool());
        assert_eq!((origin.x, origin.y), (WORK.left, WORK.top));
        if group {
            let a = p(A.x + 8, A.y + 40);
            let c = p(C.x + 8, C.y + 40);
            probe.message(WM_LBUTTONDOWN, BUTTON, a);
            probe.message(WM_LBUTTONUP, 0, a);
            probe.message(WM_LBUTTONDOWN, BUTTON | CTRL, c);
            probe.message(WM_LBUTTONUP, CTRL, c);
        }
        let at = |delta| p(A.x + grab + delta, A.y + 40);
        let down = probe.message(WM_LBUTTONDOWN, BUTTON, at(0));
        let below = probe.message(WM_MOUSEMOVE, BUTTON, at(3));
        let same_cell = probe.message(WM_MOUSEMOVE, BUTTON, at(4));
        let moved = probe.message(WM_MOUSEMOVE, BUTTON, at(last_move));
        let up = probe.message(WM_LBUTTONUP, 0, at(end));
        let selection = if group { json!([0, 1]) } else { json!([0]) };
        assert_eq!(down["selection"], selection, "{label}");
        assert_eq!(down["capture"], true, "{label}");
        assert_eq!(below["ghost"], Value::Null, "{label}");
        assert_eq!(same_cell["ghost"]["delta"], json!([4, 0]), "{label}");
        assert_eq!(same_cell["ghost"]["placements"], json!([]), "{label}");
        assert_eq!(moved["ghost"]["delta"], json!([last_move, 0]), "{label}");
        assert_eq!(up["selection"], selection, "{label}");
        assert!(up["ghost"].is_null(), "{label}");
        assert_eq!(up["capture"], false, "{label}");
        let x = if right { B.x - 20 } else { A.x - 20 };
        assert_eq!(
            up["cells"][0]["screen"],
            json!([x, A.y]),
            "{label}: moved={moved} up={up}"
        );
        assert_eq!(
            up["cells"][1]["screen"],
            json!([if group { x } else { C.x - 20 }, C.y]),
            "{label}"
        );
        assert_eq!(up["action"]["kind"] == "reorder", right, "{label}");
        cases.push(json!({
            "case":label, "down":down, "move_3":below, "move_4":same_cell, "last_move":moved, "release":up,
        }));
    }
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop/cursor-drag-check");
    fs::create_dir_all(&out)?;
    fs::write(
        report_path(&out.join("drag-hwnd.json"))?,
        serde_json::to_vec_pretty(&json!({
            "private_desktop":true, "actual_input_desktop_unchanged":true, "production_wndproc":true,
            "fixture_geometry_dpi":144, "actual_window_dpi":measured_dpi,
            "work_area_screen":[WORK.left,WORK.top,WORK.right,WORK.bottom], "cases":cases,
        }))?,
    )?;
    Ok(())
}

#[test]
#[ignore = "requires an interactive Windows session with permission to create an inactive desktop"]
fn isolated_hwnd_drag_landing() {
    std::thread::spawn(|| on_inactive_desktop(check).map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "requires an interactive Windows session with permission to create an inactive desktop"]
fn isolated_hwnd_recorded_dense_pair() {
    fn check_pair(instance: HINSTANCE) -> Result<()> {
        let case = dense::cases()
            .into_iter()
            .find(|case| case.selected.len() == 2)
            .unwrap();
        let host = Rc::new(ReplayHost::recorded_shell_order(case.seeds.clone()));
        let work = dense::WORK;
        let area = Area {
            work,
            monitor: work,
        };
        let dir = std::env::temp_dir().join(format!("desktop-dense-hwnd-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let store = dir.join("layout.json");
        let model = Model::with_organizer(&*host, area, 144, Some(Some(store.clone())))?;
        let probe = Probe::with_model(instance, host.clone(), model, work)?;
        assert_eq!(dense::cells(&probe.1.model.borrow()), case.before);
        for &(at, ctrl) in &case.selection_clicks {
            let flags = if ctrl { CTRL } else { 0 };
            probe.send(WM_LBUTTONDOWN, flags | BUTTON, at);
            probe.send(WM_LBUTTONUP, flags, at);
        }
        probe.send(WM_LBUTTONDOWN, BUTTON, case.press);
        assert_eq!(probe.1.model.borrow().input.selected(), &case.selected);
        probe.send(WM_MOUSEMOVE, BUTTON, case.release);
        dense::check_preview(&case, &probe.1.model.borrow());
        assert_eq!(dense::cells(&probe.1.model.borrow()), case.before);
        probe.send(WM_LBUTTONUP, 0, case.release);
        assert_eq!(dense::cells(&probe.1.model.borrow()), case.after);
        assert!(
            probe
                .1
                .model
                .borrow()
                .organizer_placement_preview()
                .is_none()
        );
        drop(probe);
        let reloaded = Model::with_organizer(&*host, area, 144, Some(Some(store.clone())))?;
        assert_eq!(dense::cells(&reloaded), case.after);
        drop(reloaded);
        fs::remove_file(store.with_extension("lock"))?;
        fs::remove_file(store)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    std::thread::spawn(|| on_inactive_desktop(check_pair).map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}
