//! Single-use ExplorerBrowser, only on the check's private STA.
//! Never expose the control, a path argument or a navigation callback to
//! production. The original preview remains the sole popup owner.
use crate::AppResult;
use crate::session::isolated;
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            Com::*,
            Threading::{GetCurrentProcessId, GetCurrentThreadId},
        },
        UI::{
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
    core::{IUnknown, Interface, Ref, implement},
};

mod items;
mod owner;
pub(super) mod services;
use items::Pair;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Experiment {
    Source,
    Owner,
    Services,
}

fn hr(e: windows::core::Error) -> String {
    format!("Shell 视图 HRESULT=0x{:08x}", e.code().0)
}

#[track_caller]
fn own(hwnd: HWND, owner: HWND) -> bool {
    let mut pid = 0;
    let same_thread =
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) == GetCurrentThreadId() };
    let same_process = unsafe { pid == GetCurrentProcessId() };
    let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    let valid = same_thread && same_process && visible;
    if !valid {
        let line = std::panic::Location::caller().line();
        let is_owner = hwnd == owner;
        let child = unsafe { IsChild(owner, hwnd) }.as_bool();
        let window = unsafe { IsWindow(Some(hwnd)) }.as_bool();
        println!(
            r#"{{"host_line":{line},"is_owner":{is_owner},"is_child":{child},"is_window":{window},"same_pid":{same_process},"same_sta_thread":{same_thread},"visible":{visible}}}"#
        );
    }
    valid
}

#[track_caller]
fn class(hwnd: HWND, owner: HWND) -> AppResult<String> {
    verify!(own(hwnd, owner));
    let mut text = [0; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut text) } as usize;
    verify!(n > 0 && n < text.len() - 1);
    let name = String::from_utf16_lossy(&text[..n]);
    verify!(
        name.bytes()
            .all(|c| c.is_ascii_graphic() && !matches!(c, b'"' | b'\\'))
    );
    Ok(name)
}

#[track_caller]
fn outer(hwnd: HWND) -> AppResult<()> {
    verify!(isolated() && class(hwnd, hwnd)? == "RustIconLayer.Preview");
    verify!(
        unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd
            && unsafe { GetAncestor(hwnd, GA_ROOTOWNER) } == hwnd
    );
    Ok(())
}

fn identity<T: Interface>(obj: &T) -> AppResult<IUnknown> {
    obj.cast::<IUnknown>().map_err(hr)
}

// This event sink never owns the browser or the view. Reject every navigation
// other than the first absolute browse to the already pinned fixture.
struct Gate {
    owner: HWND,
    pair: Pair,
    pending: Cell<bool>,
    created: Cell<bool>,
    complete: Cell<bool>,
    rejected: Cell<bool>,
}

impl Gate {
    #[track_caller]
    fn valid(&self) -> AppResult<()> {
        verify!(!self.rejected.get());
        outer(self.owner)?;
        self.pair.validate()
    }

    fn allow(&self, condition: bool) -> windows::core::Result<()> {
        if condition && self.valid().is_ok() {
            Ok(())
        } else {
            self.rejected.set(true);
            Err(E_ACCESSDENIED.into())
        }
    }
}

#[implement(IExplorerBrowserEvents, Agile = false)]
struct Events(Rc<Gate>);

impl IExplorerBrowserEvents_Impl for Events_Impl {
    fn OnNavigationPending(&self, folder: *const ITEMIDLIST) -> windows::core::Result<()> {
        self.0
            .allow(!self.0.pending.replace(true) && self.0.pair.is_root(folder))
    }
    fn OnViewCreated(&self, view: Ref<IShellView>) -> windows::core::Result<()> {
        self.0
            .allow(self.0.pending.get() && !self.0.created.replace(true) && view.as_ref().is_some())
    }
    fn OnNavigationComplete(&self, folder: *const ITEMIDLIST) -> windows::core::Result<()> {
        self.0.allow(
            self.0.pending.get() && !self.0.complete.replace(true) && self.0.pair.is_root(folder),
        )
    }
    fn OnNavigationFailed(&self, _folder: *const ITEMIDLIST) -> windows::core::Result<()> {
        self.0.rejected.set(true);
        Ok(())
    }
}

const OPTIONS: EXPLORER_BROWSER_OPTIONS =
    EXPLORER_BROWSER_OPTIONS(EBO_NAVIGATEONCE.0 | EBO_NOTRAVELLOG.0 | EBO_NOPERSISTVIEWSTATE.0);

struct Browser {
    control: IExplorerBrowser,
    gate: Rc<Gate>,
    cookie: Option<u32>,
    initialized: bool,
}

impl Browser {
    #[track_caller]
    fn valid(&self) -> AppResult<()> {
        self.gate.valid()?;
        verify!(unsafe { self.control.GetOptions() }.map_err(hr)? == OPTIONS);
        Ok(())
    }

    fn mount(owner: HWND, pair: Pair) -> AppResult<Self> {
        let gate = Rc::new(Gate {
            owner,
            pair,
            pending: Cell::new(false),
            created: Cell::new(false),
            complete: Cell::new(false),
            rejected: Cell::new(false),
        });
        gate.valid()?;
        let mut rect = RECT::default();
        unsafe { GetClientRect(owner, &mut rect) }.map_err(hr)?;
        verify!(rect.right > 0 && rect.bottom > 0);
        rect.left = rect.right / 2;
        let settings = FOLDERSETTINGS {
            ViewMode: FVM_LIST.0 as u32,
            fFlags: (FWF_NOBROWSERVIEWSTATE.0
                | FWF_NOSUBFOLDERS.0
                | FWF_NOWEBVIEW.0
                | FWF_SHOWSELALWAYS.0) as u32,
        };
        let mut b = Self {
            control: unsafe { CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER) }
                .map_err(hr)?,
            gate,
            cookie: None,
            initialized: false,
        };
        unsafe {
            b.control.SetOptions(OPTIONS).map_err(hr)?;
            b.valid()?;
            b.control
                .Initialize(owner, &rect, Some(&settings))
                .map_err(hr)?;
            b.initialized = true;
            let events: IExplorerBrowserEvents = Events(b.gate.clone()).into();
            b.cookie = Some(b.control.Advise(&events).map_err(hr)?);
            b.valid()?;
            b.control
                .BrowseToIDList(b.gate.pair.root.ptr(), SBSP_ABSOLUTE)
                .map_err(hr)?;
        }
        Ok(b)
    }

    #[track_caller]
    fn active(&self) -> AppResult<IShellView> {
        self.valid()?;
        verify!(self.gate.pending.get() && self.gate.created.get() && self.gate.complete.get());
        unsafe { self.control.GetCurrentView() }.map_err(hr)
    }

    fn wait(&self) -> AppResult<IShellView> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            self.valid()?;
            if self.gate.complete.get() && self.gate.created.get() {
                let view = self.active()?;
                let folder = view.cast::<IFolderView2>().map_err(hr)?;
                self.gate.pair.folder(&folder)?;
                let n = unsafe { folder.ItemCount(SVGIO_ALLVIEW) }.map_err(hr)?;
                verify!((0..=2).contains(&n));
                if n == 2 {
                    self.gate.pair.all(&folder)?;
                    return Ok(view);
                }
            }
            Self::pump()?;
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("等待真实 Shell 视图及两项夹具超时".into())
    }

    fn pump() -> AppResult<()> {
        // Enumeration is asynchronous. Pump STA work without translating
        // accelerators or delivering user commands to any child window.
        let mut msg = MSG::default();
        for _ in 0..64 {
            if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                break;
            }
            if msg.message == WM_QUIT {
                unsafe { PostQuitMessage(msg.wParam.0 as i32) };
                return Err("Shell 视图初始化中止".into());
            }
            if !matches!(msg.message,
                WM_KEYFIRST..=WM_KEYLAST | WM_MOUSEFIRST..=WM_MOUSELAST |
                WM_NCMOUSEMOVE..=WM_NCXBUTTONDBLCLK | WM_CONTEXTMENU |
                WM_COMMAND | WM_SYSCOMMAND | WM_APPCOMMAND | WM_HOTKEY | WM_DROPFILES
            ) {
                unsafe { DispatchMessageW(&msg) };
            }
        }

        Ok(())
    }
    fn shutdown(&mut self) -> AppResult<()> {
        let unadvise = self
            .cookie
            .take()
            .map(|cookie| unsafe { self.control.Unadvise(cookie) }.map_err(hr));
        if std::mem::take(&mut self.initialized) {
            unsafe { self.control.Destroy() }.map_err(hr)?;
        }
        unadvise.unwrap_or(Ok(()))
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

pub(super) struct Host {
    view: IShellView,
    browser: Browser,
    hwnd: HWND,
    synced: Cell<bool>,
    experiment: Experiment,
}

impl Host {
    pub(super) fn new(parent: HWND, root: &Path, paths: &[PathBuf]) -> AppResult<Self> {
        Self::mount(parent, root, paths, Experiment::Source)
    }

    pub(super) fn for_owner(parent: HWND, root: &Path, paths: &[PathBuf]) -> AppResult<Self> {
        Self::mount(parent, root, paths, Experiment::Owner)
    }

    pub(super) fn for_services(parent: HWND, root: &Path, paths: &[PathBuf]) -> AppResult<Self> {
        Self::mount(parent, root, paths, Experiment::Services)
    }

    fn mount(
        parent: HWND,
        root: &Path,
        paths: &[PathBuf],
        experiment: Experiment,
    ) -> AppResult<Self> {
        outer(parent)?;
        let browser = Browser::mount(parent, Pair::open(root, paths, experiment)?)?;
        let view = browser.wait()?;
        let hwnd = unsafe { view.GetWindow() }.map_err(hr)?;
        let host = Self {
            view,
            browser,
            hwnd,
            synced: Cell::new(false),
            experiment,
        };
        host.current()?;
        if experiment == Experiment::Source {
            host.describe()?;
        }
        Ok(host)
    }

    pub(super) fn hwnd(&self) -> HWND {
        self.hwnd
    }

    // The list posts its initial selection work after enumeration. Unlike the
    // other studies, A has no popup loop between mount and the first selection.
    pub(super) fn settle(&self) -> AppResult<()> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(400) {
            self.browser.valid()?;
            Browser::pump()?;
            std::thread::sleep(Duration::from_millis(5));
        }
        self.current().map(|_| ())
    }

    pub(super) fn measure_interfaces(&self, ids: &[usize]) -> AppResult<()> {
        self.verify(ids)?;
        super::explorer_probe::local(&self.view, ids.is_empty());
        self.verify(ids)
    }

    pub(super) fn check_array(&self, array: &IShellItemArray, ids: &[usize]) -> AppResult<()> {
        self.browser.valid()?;
        self.browser.gate.pair.check_array(array, ids)
    }

    fn current(&self) -> AppResult<IFolderView2> {
        let active = self.browser.active()?;
        verify!(identity(&active)? == identity(&self.view)?);
        verify!(unsafe { active.GetWindow() }.map_err(hr)? == self.hwnd);
        verify!(
            own(self.hwnd, self.browser.gate.owner)
                && unsafe { IsChild(self.browser.gate.owner, self.hwnd) }.as_bool()
        );
        let folder = active.cast::<IFolderView2>().map_err(hr)?;
        self.browser.gate.pair.folder(&folder)?;
        self.browser.gate.pair.all(&folder)?;
        Ok(folder)
    }

    fn describe(&self) -> AppResult<()> {
        let owner = self.browser.gate.owner;
        let mut path = Vec::new();
        let mut node = self.hwnd;
        loop {
            verify!(path.len() < 16);
            path.push(class(node, owner)?);
            if node == owner {
                break;
            }
            node = unsafe { GetParent(node) }.map_err(hr)?;
        }
        // Adjacent open-source versions try this query on candidate windows.
        // Here it is a counterfactual check on OUR top-level window only.
        // Never interpret a reply as an interface or query any other HWND.
        outer(owner)?;
        let zero =
            unsafe { SendMessageW(owner, WM_USER + 7, Some(WPARAM(0)), Some(LPARAM(0))) }.0 == 0;
        println!(
            r#"{{"view_to_owner":{path:?},"outer":"custom_preview","top_level":true,"owner_query_zero":{zero},"options":{},"navigation":"single_pinned_complete"}}"#,
            OPTIONS.0
        );
        let control = &self.browser.control;
        let direct = control.cast::<IShellBrowser>();
        let service = control
            .cast::<IServiceProvider>()
            .and_then(|s| unsafe { s.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) });
        for (source, browser) in [
            ("IExplorerBrowser.QI", direct),
            ("SID_STopLevelBrowser", service),
        ] {
            let browser = match browser {
                Ok(b) => b,
                Err(e) => {
                    println!(
                        r#"{{"browser":"{source}","IShellBrowser":false,"hr":"0x{:08x}"}}"#,
                        e.code().0
                    );
                    continue;
                }
            };
            let active = unsafe { browser.QueryActiveShellView() };
            match active {
                Ok(view) => {
                    let same = identity(&self.view)? == identity(&view)?;
                    println!(
                        r#"{{"browser":"{source}","IShellBrowser":true,"active_view":"returned","same_view":{same}}}"#
                    );
                    verify!(same);
                }
                Err(e) => println!(
                    r#"{{"browser":"{source}","IShellBrowser":true,"active_view":"unavailable","hr":"0x{:08x}"}}"#,
                    e.code().0
                ),
            }
        }
        Ok(())
    }

    pub(super) fn sync(&self, indices: &[usize]) -> AppResult<()> {
        self.synced.set(false);
        let pair = &self.browser.gate.pair;
        self.current().map_err(|e| format!("sync.before: {e}"))?;
        pair.select(&self.view, indices)?;
        pair.selection(
            &self.view,
            &self.current().map_err(|e| format!("sync.after: {e}"))?,
            indices,
            true,
        )?;
        self.browser.valid()?;
        self.synced.set(true);
        Ok(())
    }

    pub(super) fn verify(&self, indices: &[usize]) -> AppResult<()> {
        verify!(self.synced.get());
        let folder = self.current()?;
        self.browser
            .gate
            .pair
            .selection(&self.view, &folder, indices, false)?;
        self.browser.valid()
    }

    pub(super) fn context(&self, indices: &[usize]) -> AppResult<IContextMenu> {
        self.verify(indices)?;
        let kind = if indices.is_empty() {
            SVGIO_BACKGROUND
        } else {
            SVGIO_SELECTION
        };
        let context = unsafe { self.view.GetItemObject(kind) }
            .map_err(|e| format!("IShellView.GetItemObject(menu): {}", hr(e)))?;
        self.verify(indices)?;
        Ok(context)
    }

    pub(super) fn close(self) -> AppResult<()> {
        let Self {
            view,
            mut browser,
            hwnd,
            ..
        } = self;
        drop(view);
        browser.shutdown()?;
        verify!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        browser.gate.valid()
    }
}
