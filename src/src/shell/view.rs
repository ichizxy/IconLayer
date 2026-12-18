//! Local Shell views for previews and the desktop namespace. Only a local desktop
//! view can own a background popup; neither view receives input or executes verbs.
//! No site, Explorer window or global
//! view state is shared. The binding and all interface references stay on
//! the owning STA; every menu asks for a fresh SVGIO_BACKGROUND object.
use super::{Pidl, error};
use crate::{AppResult, snapshot::Bound};
use std::{
    cell::Cell,
    fs::File,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::EnhancedStorage::{PKEY_ItemNameDisplay, PKEY_ItemTypeText},
        System::{
            Com::*,
            Threading::{GetCurrentProcessId, GetCurrentThreadId},
        },
        UI::{
            Input::KeyboardAndMouse::GetFocus,
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, Ref, implement, w},
};

const OPTIONS: EXPLORER_BROWSER_OPTIONS =
    EXPLORER_BROWSER_OPTIONS(EBO_NAVIGATEONCE.0 | EBO_NOTRAVELLOG.0 | EBO_NOPERSISTVIEWSTATE.0);
fn require(condition: bool) -> AppResult<()> {
    condition
        .then_some(())
        .ok_or_else(|| "预览视图不可用".into())
}
fn local(hwnd: HWND) -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid)) == GetCurrentThreadId()
            && pid == GetCurrentProcessId()
    }
}

struct Pane {
    owner: HWND,
    host: HWND,
}
impl Pane {
    fn open(owner: HWND) -> AppResult<Self> {
        require(local(owner))?;
        let host = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                w!("Static"),
                None,
                WS_CHILD | WS_DISABLED,
                0,
                0,
                128,
                96,
                Some(owner),
                None,
                None,
                None,
            )
        }
        .map_err(error)?;
        let pane = Self { owner, host };
        pane.check()?;
        Ok(pane)
    }
    fn ours(&self) -> bool {
        local(self.owner) && local(self.host) && unsafe { GetParent(self.host) } == Ok(self.owner)
    }
    fn check(&self) -> AppResult<()> {
        require(
            self.ours()
                && unsafe {
                    !IsWindowVisible(self.host).as_bool()
                        && !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(self.host)
                            .as_bool()
                        && GetWindowLongW(self.host, GWL_STYLE) as u32 & WS_VISIBLE.0 == 0
                        && GetFocus() != self.host
                        && !IsChild(self.host, GetFocus()).as_bool()
                },
        )
    }
}
impl Drop for Pane {
    fn drop(&mut self) {
        if self.ours() {
            unsafe {
                let _ = DestroyWindow(self.host);
            }
        }
    }
}

struct Binding {
    pane: Pane,
    preview: Option<(Bound, File)>,
    root: Pidl,
    pending: Cell<bool>,
    created: Cell<bool>,
    loaded: Cell<bool>,
    rejected: Cell<bool>,
}
impl Binding {
    fn valid(&self) -> AppResult<()> {
        require(!self.rejected.get())?;
        self.pane.check()?;
        if let Some((dir, _)) = &self.preview {
            dir.validate()?;
        }
        Ok(())
    }
    fn equal(&self, id: *const ITEMIDLIST) -> bool {
        !id.is_null() && unsafe { ILIsEqual(self.root.ptr(), id) }.as_bool()
    }
    fn accept(&self, ok: bool) -> windows::core::Result<()> {
        if ok && self.valid().is_ok() {
            return Ok(());
        }
        self.rejected.set(true);
        Err(E_ACCESSDENIED.into())
    }
}

// The event sink holds no reference to the control, and never routes a
// second navigation even if the control asks synchronously during teardown.
#[implement(IExplorerBrowserEvents, Agile = false)]
struct Events(Rc<Binding>);
impl IExplorerBrowserEvents_Impl for Events_Impl {
    fn OnNavigationPending(&self, id: *const ITEMIDLIST) -> windows::core::Result<()> {
        self.0
            .accept(!self.0.pending.replace(true) && self.0.equal(id))
    }
    fn OnViewCreated(&self, view: Ref<IShellView>) -> windows::core::Result<()> {
        self.0.accept(
            self.0.pending.get() && !self.0.created.replace(true) && view.as_ref().is_some(),
        )
    }
    fn OnNavigationComplete(&self, id: *const ITEMIDLIST) -> windows::core::Result<()> {
        self.0
            .accept(self.0.pending.get() && !self.0.loaded.replace(true) && self.0.equal(id))
    }
    fn OnNavigationFailed(&self, _: *const ITEMIDLIST) -> windows::core::Result<()> {
        self.0.rejected.set(true);
        Ok(())
    }
}

pub struct View {
    browser: IExplorerBrowser,
    binding: Rc<Binding>,
    initialized: bool,
    cookie: Option<u32>,
}

impl View {
    fn open(owner: HWND, dir: &Bound) -> AppResult<Self> {
        let lease = dir.lock_directory()?;
        let root = Pidl::new(&dir.source)?;
        Self::bind(owner, root, Some((dir.clone(), lease)))
    }

    pub(crate) fn desktop(owner: HWND) -> AppResult<Self> {
        Self::bind(owner, Pidl::desktop()?, None)
    }

    fn bind(owner: HWND, root: Pidl, preview: Option<(Bound, File)>) -> AppResult<Self> {
        let desktop = preview.is_none();
        let pane = Pane::open(owner)?;
        let host = pane.host;
        let binding = Rc::new(Binding {
            pane,
            preview,
            root,
            pending: Cell::new(false),
            created: Cell::new(false),
            loaded: Cell::new(false),
            rejected: Cell::new(false),
        });
        let browser = unsafe { CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER) }
            .map_err(error)?;
        let settings = FOLDERSETTINGS {
            ViewMode: if desktop { FVM_ICON } else { FVM_LIST }.0 as u32,
            fFlags: (FWF_NOBROWSERVIEWSTATE.0
                | FWF_NOWEBVIEW.0
                | if desktop {
                    FWF_DESKTOP
                } else {
                    FWF_NOSUBFOLDERS
                }
                .0) as u32,
        };
        let mut view = Self {
            browser,
            binding,
            initialized: false,
            cookie: None,
        };
        unsafe {
            view.browser.SetOptions(OPTIONS).map_err(error)?;
            view.check()?;
            let rect = RECT {
                right: 128,
                bottom: 96,
                ..Default::default()
            };
            view.browser
                .Initialize(host, &rect, Some(&settings))
                .map_err(error)?;
            view.initialized = true;
            let events: IExplorerBrowserEvents = Events(view.binding.clone()).into();
            view.cookie = Some(view.browser.Advise(&events).map_err(error)?);
            view.check()?;
            view.browser
                .BrowseToIDList(view.binding.root.ptr(), SBSP_ABSOLUTE)
                .map_err(error)?;
        }
        // Do not pump the application's queue or translate accelerators.
        // Only the private subtree's posted control messages are eligible.
        let until = Instant::now() + Duration::from_millis(if desktop { 500 } else { 80 });
        while !view.binding.loaded.get() || !view.binding.created.get() {
            require(Instant::now() < until)?;
            view.check()?;
            let mut msg = MSG::default();
            if unsafe { PeekMessageW(&mut msg, Some(host), WM_USER, 0xffff, PM_REMOVE) }.as_bool() {
                if msg.message == WM_QUIT {
                    unsafe { PostQuitMessage(msg.wParam.0 as i32) };
                    return Err("窗口即将关闭".into());
                }
                unsafe {
                    DispatchMessageW(&msg);
                }
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(view)
    }

    pub fn host(&self) -> HWND {
        self.binding.pane.host
    }
    fn check(&self) -> AppResult<()> {
        self.binding.valid()?;
        require(unsafe { self.browser.GetOptions() }.map_err(error)? == OPTIONS)
    }
    fn current(&self) -> AppResult<(IShellView, HWND, IFolderView2)> {
        self.check()?;
        require(self.binding.loaded.get() && self.binding.created.get())?;
        unsafe {
            let view: IShellView = self.browser.GetCurrentView().map_err(error)?;
            let hwnd = view.GetWindow().map_err(error)?;
            require(
                local(hwnd)
                    && IsChild(self.host(), hwnd).as_bool()
                    && !IsWindowVisible(hwnd).as_bool(),
            )?;
            let folder = view.cast::<IFolderView2>().map_err(error)?;
            let persist: IPersistFolder2 = folder.GetFolder().map_err(error)?;
            let current = Pidl(persist.GetCurFolder().map_err(error)?);
            require(
                self.binding.equal(current.ptr())
                    && folder.ItemCount(SVGIO_SELECTION).map_err(error)? == 0,
            )?;
            self.check()?;
            Ok((view, hwnd, folder))
        }
    }

    pub(crate) fn folder_view(&self) -> AppResult<IFolderView2> {
        self.current().map(|(_, _, folder)| folder)
    }

    pub(crate) fn desktop_menu(&self) -> AppResult<IContextMenu> {
        let (view, hwnd, folder) = self.current()?;
        let flags = unsafe { folder.GetCurrentFolderFlags() }.map_err(error)?;
        require(self.binding.preview.is_none() && flags & FWF_DESKTOP.0 as u32 != 0)?;
        let menu = unsafe { view.GetItemObject(SVGIO_BACKGROUND) }.map_err(error)?;
        require(self.current()?.1 == hwnd)?;
        Ok(menu)
    }

    pub(crate) fn desktop_popup_owner(
        &self,
        surface: HWND,
    ) -> AppResult<Option<(HWND, IShellBrowser)>> {
        require(self.binding.preview.is_none() && self.binding.pane.owner == surface)?;
        let (_, hwnd, folder) = self.current()?;
        let flags = unsafe { folder.GetCurrentFolderFlags() }.map_err(error)?;
        require(flags & FWF_DESKTOP.0 as u32 != 0)?;
        let Ok(browser) = self.browser.cast::<IShellBrowser>() else {
            return Ok(None);
        };
        let Ok(active) = (unsafe { browser.QueryActiveShellView() }) else {
            return Ok(None);
        };
        require(unsafe { active.GetWindow() }.map_err(error)? == hwnd)?;
        require(self.current()?.1 == hwnd)?;
        Ok(Some((hwnd, browser)))
    }

    pub fn background(&self) -> AppResult<Background> {
        let (view, hwnd, folder) = self.current()?;
        let columns = Columns::read(&folder);
        let menu = unsafe { view.GetItemObject(SVGIO_BACKGROUND) }.map_err(error)?;
        require(self.current()?.1 == hwnd)?;
        Ok(Background {
            menu,
            hwnd,
            columns,
        })
    }
}
impl Drop for View {
    fn drop(&mut self) {
        self.binding.rejected.set(true);
        unsafe {
            if let Some(cookie) = self.cookie.take() {
                let _ = self.browser.Unadvise(cookie);
            }
            if self.initialized {
                let _ = self.browser.Destroy();
            }
        }
    }
}

pub struct Background {
    pub menu: IContextMenu,
    pub hwnd: HWND,
    pub columns: Columns,
}

#[derive(Default, Clone, Copy)]
pub struct Columns {
    pub name: bool,
    pub kind: bool,
    pub applied: &'static str,
}
impl Columns {
    pub(super) fn read(view: &IFolderView2) -> Self {
        let mut out = Self {
            applied: "unknown",
            ..Default::default()
        };
        unsafe {
            if let Ok(manager) = view.cast::<IColumnManager>()
                && let Ok(n @ 1..=4096) = manager.GetColumnCount(CM_ENUM_ALL)
            {
                let mut keys = vec![PROPERTYKEY::default(); n as usize];
                if manager.GetColumns(CM_ENUM_ALL, &mut keys).is_ok() {
                    out.name = keys.contains(&PKEY_ItemNameDisplay);
                    out.kind = keys.contains(&PKEY_ItemTypeText);
                }
            }
            if let Ok(n @ 1..=64) = view.GetSortColumnCount() {
                let mut sort = vec![SORTCOLUMN::default(); n as usize];
                if view.GetSortColumns(&mut sort).is_ok() {
                    out.applied = if sort[0].propkey == PKEY_ItemNameDisplay {
                        "name"
                    } else if sort[0].propkey == PKEY_ItemTypeText {
                        "type"
                    } else {
                        "other"
                    };
                }
            }
        }
        out
    }
}

#[derive(Default)]
pub struct Preview(Cell<Option<View>>);
impl Preview {
    pub fn background(&self, owner: HWND, dir: &Bound) -> AppResult<(HWND, Background)> {
        let view = match self.0.take() {
            Some(v) => {
                let (current, _) = v.binding.preview.as_ref().ok_or("预览目录已失效")?;
                require(
                    v.binding.pane.owner == owner
                        && current.source == dir.source
                        && current
                            .version
                            .zip(dir.version)
                            .is_some_and(|(a, b)| a.same_file(&b)),
                )?;
                v
            }
            None => View::open(owner, dir)?,
        };
        let bg = view.background()?;
        let host = view.host();
        self.0.set(Some(view));
        Ok((host, bg))
    }
    pub fn close(&self) {
        drop(self.0.take());
    }
    pub fn verify(&self, child: HWND) -> AppResult<()> {
        let view = self.0.take().ok_or("预览视图已关闭")?;
        let outcome = view
            .current()
            .and_then(|(_, hwnd, _)| require(hwnd == child));
        self.0.set(Some(view));
        outcome
    }
}
