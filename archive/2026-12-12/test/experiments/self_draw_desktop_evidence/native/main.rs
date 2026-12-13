use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    error::Error,
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW, Variant::VARIANT},
        UI::{
            Controls::*,
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCWSTR, w},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MARKER: &str = ".self-draw-desktop-fixture";

struct Com;
impl Com {
    unsafe fn new() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) }
    }
}

fn check_own(window: HWND) -> Result<()> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if pid != std::process::id() {
        return Err("Refusing to act on a foreign HWND".into());
    }
    Ok(())
}

fn pump(ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if Instant::now() >= until {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

unsafe fn desktop() -> Result<(IShellView, IFolderView2)> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let dispatch =
            windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut 0, SWFO_NEEDDISPATCH)?;
        let provider: IServiceProvider = dispatch.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        let shell = browser.QueryActiveShellView()?;
        let view = shell.cast()?;
        Ok((shell, view))
    }
}

unsafe fn shell_size(view: &IFolderView2) -> Result<(FOLDERVIEWMODE, i32)> {
    let mut mode = FOLDERVIEWMODE::default();
    let mut size = 0;
    unsafe { view.GetViewModeAndIconSize(&mut mode, &mut size)? };
    Ok((mode, size))
}

fn desktop_snapshot() -> Result<Value> {
    // Do not enumerate or store identifiers of real user files; only coordinates.
    unsafe {
        let (shell, view) = desktop()?;
        let window = shell.GetWindow()?;
        let list = FindWindowExW(Some(window), None, w!("SysListView32"), None)?;
        let mut origin = POINT::default();
        if !ClientToScreen(list, &mut origin).as_bool() {
            return Err("Desktop viewport unavailable".into());
        }
        let (mode, size) = shell_size(&view)?;
        let count = view.ItemCount(SVGIO_ALLVIEW)?;
        let mut positions = Vec::new();
        for index in 0..count {
            let pidl = Pidl(view.Item(index)?);
            let p = view.GetItemPosition(pidl.0)?;
            positions.push([origin.x + p.x, origin.y + p.y]);
        }
        positions.sort_unstable();
        let flags = view.GetCurrentFolderFlags()?;
        let x = frequencies(positions.iter().map(|p| p[0]));
        let y = frequencies(positions.iter().map(|p| p[1]));
        let mut spacing = POINT::default();
        view.GetSpacing(&mut spacing)?;
        if spacing.x < 1 || spacing.y < 1 {
            return Err("Invalid desktop spacing".into());
        }
        let x_grid = residues(positions.iter().map(|p| p[0]), spacing.x);
        let y_grid = residues(positions.iter().map(|p| p[1]), spacing.y);
        Ok(
            json!({"scope":"read-only real desktop COM; positions without file names", "screen_origin":[origin.x, origin.y], "view_mode":mode.0, "icon_size_shell":size, "spacing_px":[spacing.x,spacing.y], "flags":flags, "auto_arrange":flags&1!=0, "snap_to_grid":flags&4!=0, "items":count, "selected":view.ItemCount(SVGIO_SELECTION)?, "screen_positions":positions, "x_frequency":x,"y_frequency":y,"x_grid_residues":x_grid,"y_grid_residues":y_grid}),
        )
    }
}

fn frequencies(values: impl Iterator<Item = i32>) -> BTreeMap<i32, usize> {
    let mut counts = BTreeMap::new();
    for value in values {
        *counts.entry(value).or_default() += 1;
    }
    counts
}
fn residues(values: impl Iterator<Item = i32>, spacing: i32) -> BTreeMap<i32, usize> {
    frequencies(values.map(|x| x.rem_euclid(spacing)))
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _com = unsafe { Com::new()? };
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [arg, output] if arg == "--desktop" => write_json(Path::new(output), &desktop_snapshot()?),
        [arg] if arg == "--real-check" => real::run(real::Run::Check),
        [arg] if arg == "--real-fixture-authorized" => real::run(real::Run::Messages),
        [arg] if arg == "--real-pointer-authorized" => real::run(real::Run::Pointer),
        [arg, manifest, action] if arg == "--organizer-live" => {
            organizer_live::run(Path::new(manifest), action.to_str().ok_or("Invalid action")?)
        }
        [arg, root, output] if arg == "--proxy" => {
            run_proxy(Path::new(root), Path::new(output), false)
        }
        [arg, root, output, visible] if arg == "--proxy" && visible == "--visible" => {
            run_proxy(Path::new(root), Path::new(output), true)
        }
        _ => Err("Usage: --desktop JSON | --proxy FIXTURE JSON [--visible] | --real-check | --real-fixture-authorized | --real-pointer-authorized | --organizer-live MANIFEST ACTION".into()),
    }
}

fn write_json(path: &Path, data: &Value) -> Result<()> {
    std::fs::write(path, serde_json::to_vec_pretty(data)?)?;
    Ok(())
}

mod proxy;
mod real;
mod organizer_live;
use proxy::run_proxy;
