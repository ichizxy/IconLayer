//! Explicit fixture or read-only namespace investigation of the system view.
//! Never reparents, hides or filters the user's existing Explorer desktop.
mod host_identity;
mod preview;
use crate::application::AppResult;
pub(in crate::platform::windows) use preview::collection_check;
pub(in crate::platform::windows) use preview::collection_run;
pub(in crate::platform::windows) use preview::direct_run;
pub(in crate::platform::windows) use preview::glass_run;
pub(in crate::platform::windows) use preview::run as preview;
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::Com::*,
        UI::{
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCWSTR, PWSTR, Ref, implement},
};

struct Text(PWSTR);
impl Drop for Text {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.0.cast())) }
    }
}
struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) }
    }
}
#[derive(Default)]
struct State {
    excluded: Mutex<BTreeSet<String>>,
    included: Mutex<Option<BTreeSet<String>>>,
    calls: AtomicUsize,
    namespace_seen: Mutex<BTreeSet<String>>,
    enum_flags: Mutex<BTreeSet<u32>>,
}

#[implement(IFolderFilter)]
struct Filter(Arc<State>);
impl IFolderFilter_Impl for Filter_Impl {
    fn ShouldShow(
        &self,
        folder: Ref<IShellFolder>,
        _: *const ITEMIDLIST,
        child: *const ITEMIDLIST,
    ) -> windows::core::Result<()> {
        let folder = folder.as_ref().ok_or(E_POINTER)?;
        let item: IShellItem = unsafe { SHCreateItemWithParent(None, folder, child)? };
        let name = Text(unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)? });
        let name = unsafe { name.0.to_string()? }.to_lowercase();
        self.0.calls.fetch_add(1, Ordering::Relaxed);
        if name.starts_with("::{") {
            self.0
                .namespace_seen
                .lock()
                .map_err(|_| E_FAIL)?
                .insert(name.clone());
        }
        if self
            .0
            .included
            .lock()
            .map_err(|_| E_FAIL)?
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(&name))
        {
            return Err(S_FALSE.into());
        }
        if self.0.excluded.lock().map_err(|_| E_FAIL)?.contains(&name) {
            // IFolderFilter uses S_FALSE as an exclusion, not a failure.
            Err(S_FALSE.into())
        } else {
            Ok(())
        }
    }
    fn GetEnumFlags(
        &self,
        _: Ref<IShellFolder>,
        _: *const ITEMIDLIST,
        _: *mut HWND,
        flags: *mut u32,
    ) -> windows::core::Result<()> {
        if flags.is_null() {
            return Err(E_POINTER.into());
        }
        let requested = (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32;
        // This parameter is an output, so do not read the caller's memory.
        unsafe {
            *flags = requested;
        }
        self.0
            .enum_flags
            .lock()
            .map_err(|_| E_FAIL)?
            .insert(requested);
        Ok(())
    }
}

struct Host {
    browser: IExplorerBrowser,
    parent: HWND,
    owns_parent: bool,
}
impl Host {
    fn new(flags: u32) -> AppResult<Self> {
        unsafe {
            let parent = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                windows::core::w!("STATIC"),
                windows::core::w!("Native Shell filter fixture"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                640,
                480,
                None,
                None,
                None,
                None,
            )?;
            Self::attach(parent, flags, true)
        }
    }
    fn attach(parent: HWND, flags: u32, owns_parent: bool) -> AppResult<Self> {
        Self::attach_site(parent, flags, owns_parent, None)
    }
    fn attach_site(
        parent: HWND,
        flags: u32,
        owns_parent: bool,
        site: Option<&windows::core::IUnknown>,
    ) -> AppResult<Self> {
        unsafe {
            let browser: IExplorerBrowser =
                match CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER) {
                    Ok(browser) => browser,
                    Err(error) => {
                        if owns_parent {
                            let _ = DestroyWindow(parent);
                        }
                        return Err(error.into());
                    }
                };
            let host = Self {
                browser,
                parent,
                owns_parent,
            };
            if let Some(site) = site {
                use windows::Win32::System::Ole::IObjectWithSite;
                host.browser.cast::<IObjectWithSite>()?.SetSite(site)?;
            }
            host.browser
                .SetOptions(EBO_NOBORDER | EBO_NOTRAVELLOG | EBO_NOPERSISTVIEWSTATE)?;
            host.browser.Initialize(
                parent,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 600,
                    bottom: 400,
                },
                Some(&FOLDERSETTINGS {
                    ViewMode: FVM_ICON.0 as u32,
                    fFlags: flags,
                }),
            )?;
            Ok(host)
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let _ = self.browser.Destroy();
            if self.owns_parent {
                let _ = DestroyWindow(self.parent);
            }
        }
    }
}
fn pump() {
    unsafe {
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
fn names(view: &IFolderView) -> AppResult<BTreeSet<String>> {
    unsafe {
        let folder: IShellFolder = view.GetFolder()?;
        (0..view.ItemCount(SVGIO_ALLVIEW)?)
            .map(|index| {
                let child = Pidl(view.Item(index)?);
                let item: IShellItem = SHCreateItemWithParent(None, &folder, child.0)?;
                let name = Text(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?);
                Ok(name.0.to_string()?.to_lowercase())
            })
            .collect()
    }
}
fn wait(host: &Host, expected: &BTreeSet<String>) -> AppResult<IFolderView> {
    let until = Instant::now() + Duration::from_secs(5);
    let mut observed = None;
    loop {
        pump();
        if let Ok(view) = unsafe { host.browser.GetCurrentView::<IFolderView>() } {
            if let Ok(value) = names(&view) {
                observed = Some(value.clone());
                if value == *expected {
                    return Ok(view);
                }
            }
        }
        if Instant::now() > until {
            return Err(format!(
                "原生过滤视图未呈现预期集合：预期 {}，实际 {observed:?}",
                expected.len()
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_items(view: &IFolderView, expected: &BTreeSet<String>) -> AppResult<()> {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        pump();
        let actual = names(view)?;
        if actual == *expected {
            return Ok(());
        }
        if Instant::now() > until {
            return Err(format!("原生视图集合不完整：预期 {expected:?}，实际 {actual:?}").into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
unsafe extern "system" fn child_info(window: HWND, data: LPARAM) -> windows::core::BOOL {
    unsafe {
        // Synchronous enumeration of this process's hidden fixture view only.
        let output = &mut *(data.0 as *mut Vec<serde_json::Value>);
        let mut class = [0u16; 128];
        let length = GetClassNameW(window, &mut class);
        let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
        if class == "SysListView32" {
            use windows_sys::Win32::UI::Controls::{
                LVM_GETBKCOLOR, LVM_GETEXTENDEDLISTVIEWSTYLE, LVM_GETTEXTCOLOR,
            };
            let scalar = |message| SendMessageW(window, message, None, None).0 as u32;
            output.push(
                serde_json::json!({"class":class,"background":scalar(LVM_GETBKCOLOR),
                "text":scalar(LVM_GETTEXTCOLOR),"list_style":scalar(LVM_GETEXTENDEDLISTVIEWSTYLE)}),
            );
        } else if class == "DirectUIHWND" || class == "SHELLDLL_DefView" {
            output.push(serde_json::json!({"class":class}));
        }
        true.into()
    }
}

pub(in crate::platform::windows) fn run() -> AppResult<serde_json::Value> {
    let _ole = super::super::ole::Apartment::new()?;
    let root = std::path::absolute(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop"),
    )?;
    let target = root.join("计划.txt");
    let bytes = std::fs::read(&target)?;
    let before_desktop = super::appearance()?;
    let before_host = super::super::desktop::find_host().map(|h| h.parent as usize);
    let expected: BTreeSet<_> = std::fs::read_dir(&root)?
        .map(|entry| {
            Ok(entry?
                .path()
                .to_string_lossy()
                .replace('/', "\\")
                .to_lowercase())
        })
        .collect::<std::io::Result<_>>()?;
    let excluded = target.to_string_lossy().replace('/', "\\").to_lowercase();
    let filtered: BTreeSet<_> = expected
        .iter()
        .filter(|name| **name != excluded)
        .cloned()
        .collect();
    let ordinary = (FWF_AUTOARRANGE | FWF_NOWEBVIEW | FWF_NOBROWSERVIEWSTATE).0 as u32;
    let desktop =
        ordinary | (FWF_DESKTOP | FWF_TRANSPARENT | FWF_NOCLIENTEDGE | FWF_NOSCROLL).0 as u32;
    let mut cases = Vec::new();
    for (label, flags) in [("folder", ordinary), ("desktop_flags", desktop)] {
        let host = Host::new(flags)?;
        let site: IFolderFilterSite = host.browser.cast()?;
        let state = Arc::new(State::default());
        state
            .excluded
            .lock()
            .map_err(|_| "过滤状态不可用")?
            .insert(excluded.clone());
        let filter: IFolderFilter = Filter(state.clone()).into();
        unsafe {
            site.SetFilter(&filter)?;
            let path = crate::platform::windows::wide(&root.to_string_lossy());
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
            host.browser.BrowseToObject(&item, 0)?;
        }
        let view = wait(&host, &filtered)?;
        if super::super::desktop::find_host().map(|h| h.parent as usize) != before_host {
            return Err("把自有 Shell 视图误识别为 Explorer 桌面".into());
        }
        if state.calls.load(Ordering::Relaxed) == 0 {
            return Err("过滤回调没有执行".into());
        }
        let shell_view: IShellView = view.cast()?;
        if label == "desktop_flags" {
            host_identity::verify(&shell_view)?;
        }
        let folder2: IFolderView2 = view.cast()?;
        let applied = unsafe { folder2.GetCurrentFolderFlags()? };
        let mut windows = Vec::<serde_json::Value>::new();
        unsafe {
            let _ = EnumChildWindows(
                Some(host.parent),
                Some(child_info),
                LPARAM(&mut windows as *mut _ as isize),
            );
        }
        drop(folder2);
        unsafe {
            for index in 0..filtered.len() {
                view.SelectItem(index as i32, SVSI_SELECT.0 as u32)?;
            }
        }
        let selected = unsafe { view.ItemCount(SVGIO_SELECTION)? };
        if selected != filtered.len() as i32 {
            return Err("原生选择未限制到可见夹具".into());
        }
        state.excluded.lock().map_err(|_| "过滤状态不可用")?.clear();
        unsafe {
            shell_view.Refresh()?;
        }
        wait(&host, &expected)?;
        let automation_filter = (|| -> AppResult<serde_json::Value> {
            let background: windows::Win32::System::Com::IDispatch = unsafe {
                shell_view.GetItemObject(SVGIO_BACKGROUND)?
            };
            let dual: IShellFolderViewDual3 = background.cast()?;
            let mut samples = Vec::new();
            for text in ["计划.txt", "*.txt", "NOT System.FileName:=计划.txt", "*"] {
                let result = unsafe { dual.FilterView(&windows::core::BSTR::from(text)) };
                unsafe { shell_view.Refresh()?; }
                for _ in 0..100 { pump(); std::thread::sleep(Duration::from_millis(10)); }
                let members = names(&view)?;
                samples.push(serde_json::json!({"filter":text,"result":format!("{result:?}"),"membership_changed":members != expected,"members":members}));
            }
            Ok(serde_json::json!(samples))
        })().unwrap_or_else(|error| serde_json::json!({"error":error.to_string()}));
        drop(view);
        drop(shell_view);
        drop(site);
        drop(filter);
        drop(host);
        pump();
        if std::fs::read(&target)? != bytes
            || super::appearance()? != before_desktop
            || super::super::desktop::find_host().map(|h| h.parent as usize) != before_host
        {
            return Err("夹具原件或真实桌面状态改变".into());
        }
        cases.push(
        serde_json::json!({"mode":label,"requested_flags":flags,"applied_flags":applied,"windows":windows,"automation_filter":automation_filter,
        "source_items":expected.len(),
        "filtered_items":filtered.len(),"native_selected_visible":selected,"filter_calls":state.calls.load(Ordering::Relaxed),
        "refresh_restores_items":true,"fixture_bytes_unchanged":true,"real_desktop_unchanged":true,
            "own_bitmap_rendering":false,"foreign_view_not_mistaken_for_desktop":true,
            "lookalike_workerw_test":label=="desktop_flags"}),
    );
    }
    Ok(
        serde_json::json!({"system_filtered_view":"passed","cases":cases,
        "desktop_transparency_and_wallpaper":"not visually tested","production_enabled":false}),
    )
}
