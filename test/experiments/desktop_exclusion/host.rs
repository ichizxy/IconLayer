use super::Result;
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::{
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCWSTR},
};

pub struct Pidl(pub *mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) }
    }
}

pub struct Host {
    pub browser: IExplorerBrowser,
    pub parent: HWND,
    pub view: IFolderView2,
    pub shell: IShellView,
    pub window: HWND,
    pub list: HWND,
}

pub fn pump(ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    loop {
        unsafe {
            let mut msg = MSG::default();
            let mut dispatched = 0;
            while dispatched < 128 && PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                dispatched += 1;
            }
        }
        if Instant::now() >= until {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn own(window: HWND) -> Result<()> {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
    }
    if pid != std::process::id() {
        return Err("Refusing mutation of foreign HWND".into());
    }
    Ok(())
}

impl Host {
    pub fn new(root: &Path) -> Result<Self> {
        unsafe {
            // A STATIC control is not a top-level application window. Use a
            // normal DefWindowProc host so caption/system-close behaves normally.
            let instance = HINSTANCE(
                windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null())
                    .cast(),
            );
            let class = windows::core::w!("DesktopExclusionFixtureHostV2");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: instance,
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(windows::core::Error::from_thread().into());
            }
            let parent = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                windows::core::w!("Disposable exclusion probe"),
                WS_OVERLAPPEDWINDOW,
                -30000,
                -30000,
                680,
                500,
                None,
                None,
                None,
                None,
            )?;
            // A guard also destroys partially constructed browser/window on errors.
            struct Partial(HWND, Option<IExplorerBrowser>);
            impl Drop for Partial {
                fn drop(&mut self) {
                    unsafe {
                        if let Some(browser) = &self.1 {
                            let _ = browser.Destroy();
                        }
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
            let mut guard = Partial(parent, None);
            let browser: IExplorerBrowser =
                CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)?;
            guard.1 = Some(browser.clone());
            browser.SetOptions(EBO_NOBORDER | EBO_NOTRAVELLOG | EBO_NOPERSISTVIEWSTATE)?;
            browser
                .Initialize(
                    parent,
                    &RECT {
                        left: 0,
                        top: 0,
                        right: 640,
                        bottom: 440,
                    },
                    Some(&FOLDERSETTINGS {
                        ViewMode: FVM_ICON.0 as u32,
                        fFlags: (FWF_DESKTOP
                            | FWF_NOSCROLL
                            | FWF_NOWEBVIEW
                            | FWF_NOBROWSERVIEWSTATE
                            | FWF_NOCLIENTEDGE)
                            .0 as u32,
                    }),
                )
                .map_err(|e| format!("Initialize: {e}"))?;
            let path: Vec<u16> = root
                .to_string_lossy()
                .replace('/', "\\")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)
                .map_err(|e| format!("Parse fixture path: {e}"))?;
            browser
                .BrowseToObject(&item, 0)
                .map_err(|e| format!("BrowseToObject: {e}"))?;
            let until = Instant::now() + Duration::from_secs(5);
            let view = loop {
                pump(20);
                if let Ok(view) = browser.GetCurrentView::<IFolderView2>() {
                    if view.ItemCount(SVGIO_ALLVIEW)? == 3 {
                        break view;
                    }
                }
                if Instant::now() > until {
                    return Err("Shell enumeration timed out".into());
                }
            };
            let shell: IShellView = view.cast()?;
            let window = shell.GetWindow()?;
            let list = FindWindowExW(Some(window), None, windows::core::w!("SysListView32"), None)?;
            own(parent)?;
            own(window)?;
            own(list)?;
            view.SetCurrentFolderFlags((FWF_AUTOARRANGE | FWF_SNAPTOGRID).0 as u32, 0)?;
            // Show only this disposable window, outside the visible monitor area.
            let _ = ShowWindow(parent, SW_SHOWNOACTIVATE);
            pump(500);
            guard.1 = None;
            guard.0 = HWND::default();
            Ok(Self {
                browser,
                parent,
                view,
                shell,
                window,
                list,
            })
        }
    }
    pub fn target(&self) -> Result<Pidl> {
        unsafe {
            let folder: IShellFolder = self.view.GetFolder()?;
            for i in 0..self.view.ItemCount(SVGIO_ALLVIEW)? {
                let pidl = Pidl(self.view.Item(i)?);
                if item_name(&folder, pidl.0)?.ends_with("\\inside.txt") {
                    return Ok(pidl);
                }
            }
        }
        Err("Missing fixture target".into())
    }
    pub fn index(&self, pidl: &Pidl) -> Result<i32> {
        unsafe {
            for i in 0..self.view.ItemCount(SVGIO_ALLVIEW)? {
                let candidate = Pidl(self.view.Item(i)?);
                if ILIsEqual(candidate.0, pidl.0).as_bool() {
                    return Ok(i);
                }
            }
        }
        Err("Target no longer in view".into())
    }
    pub fn position(&self, pidl: &Pidl, p: POINT) -> Result<()> {
        own(self.window)?;
        unsafe {
            self.view.SelectAndPositionItems(
                1,
                &pidl.0.cast_const(),
                Some(&p),
                SVSI_POSITIONITEM.0 as u32,
            )?;
        }
        pump(100);
        Ok(())
    }
    pub fn select_all(&self) -> Result<i32> {
        own(self.window)?;
        unsafe {
            self.view.SelectItem(0, SVSI_DESELECTOTHERS.0 as u32)?;
            for i in 0..self.view.ItemCount(SVGIO_ALLVIEW)? {
                self.view.SelectItem(i, SVSI_SELECT.0 as u32)?;
            }
            Ok(self.view.ItemCount(SVGIO_SELECTION)?)
        }
    }
    pub fn clear_selection(&self) -> Result<()> {
        unsafe {
            self.view.SelectItem(0, SVSI_DESELECTOTHERS.0 as u32)?;
        }
        pump(20);
        Ok(())
    }
    pub fn refresh(&self) -> Result<()> {
        own(self.window)?;
        unsafe {
            self.shell.Refresh()?;
        }
        pump(500);
        Ok(())
    }
}

unsafe extern "system" fn host_proc(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wp, lp) }
}
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let _ = self.shell.UIActivate(SVUIA_DEACTIVATE.0 as u32);
            if let Err(e) = self.browser.Destroy() {
                eprintln!("Browser Destroy failed: {e}");
            }
            if let Err(e) = DestroyWindow(self.parent) {
                eprintln!("Parent DestroyWindow failed: {e}");
            }
        }
    }
}

pub fn resources() -> (u32, u32) {
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
    };
    unsafe {
        (
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
        )
    }
}

pub fn owned_windows() -> BTreeMap<String, u32> {
    unsafe extern "system" fn child(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        unsafe {
            let map = &mut *(data.0 as *mut BTreeMap<String, u32>);
            let mut name = [0; 128];
            let n = GetClassNameW(hwnd, &mut name);
            *map.entry(String::from_utf16_lossy(&name[..n.max(0) as usize]))
                .or_default() += 1;
        }
        true.into()
    }
    unsafe extern "system" fn top(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id() {
                let _ = child(hwnd, data);
                let _ = EnumChildWindows(Some(hwnd), Some(child), data);
            }
        }
        true.into()
    }
    let mut windows = BTreeMap::new();
    unsafe {
        let _ = EnumWindows(Some(top), LPARAM(&mut windows as *mut _ as isize));
    }
    windows
}

fn item_name(folder: &IShellFolder, pidl: *const ITEMIDLIST) -> Result<String> {
    unsafe {
        let item: IShellItem = SHCreateItemWithParent(None, folder, pidl)?;
        let name = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?;
        let text = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        Ok(text?)
    }
}

// Only documented COM reads of the real desktop; never send pointer messages to Explorer.
pub fn desktop_snapshot() -> Result<serde_json::Value> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let dispatch =
            windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut 0, SWFO_NEEDDISPATCH)?;
        let provider: IServiceProvider = dispatch.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        let view: IFolderView2 = browser.QueryActiveShellView()?.cast()?;
        let folder: IShellFolder = view.GetFolder()?;
        let mut items = BTreeMap::new();
        for i in 0..view.ItemCount(SVGIO_ALLVIEW)? {
            let pidl = Pidl(view.Item(i)?);
            let p = view.GetItemPosition(pidl.0)?;
            items.insert(item_name(&folder, pidl.0)?, (p.x, p.y));
        }
        let mut selected = Vec::new();
        // An empty selection may return HRESULT_FROM_WIN32(ERROR_NOT_FOUND)
        // instead of a zero-length IShellItemArray.
        if view.ItemCount(SVGIO_SELECTION)? > 0 {
            let selection: IShellItemArray = view.Items(SVGIO_SELECTION)?;
            for i in 0..selection.GetCount()? {
                let name = selection
                    .GetItemAt(i)?
                    .GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?;
                let text = name.to_string();
                CoTaskMemFree(Some(name.0.cast()));
                selected.push(text?);
            }
        }
        selected.sort();
        Ok(
            serde_json::json!({"items": items, "flags": view.GetCurrentFolderFlags()?, "selection": selected}),
        )
    }
}
