//! Private STA only. Follow positions from the projected tree, not captions
//! or command IDs. No shell command is dispatched by this driver.
use super::*;

const STEP: usize = 0x5254;
pub(in crate::menu) type RootCheck = Box<dyn Fn(HMENU, HMENU) -> AppResult<()>>;
struct Route {
    check_root: Option<RootCheck>,
    owner: HWND,
    menu: Cell<HMENU>,
    positions: Vec<usize>,
    depth: Cell<usize>,
    png: Option<PathBuf>,
    start: Instant,
    finished: Cell<bool>,
    escape: bool,
    reopen: Cell<bool>,
    root: Cell<HMENU>,
    root_window: Cell<HWND>,
    failure: RefCell<Option<String>>,
}
thread_local! {
    static ROUTE: RefCell<Option<Rc<Route>>> = const { RefCell::new(None) };
}

impl Route {
    fn tick(&self) -> AppResult<()> {
        let menu = self.menu.get();
        let depth = self.depth.get();
        if self.start.elapsed() > Duration::from_secs(5) {
            return Err(format!("原生分组第 {depth} 层显示或选取超时"));
        }
        let Some(hwnd) = windows()
            .into_iter()
            .find(|&w| inspect::popup_handle(w) == Some(menu))
        else {
            return Ok(());
        };
        let key = |key: VIRTUAL_KEY| {
            unsafe {
                PostMessageW(
                    Some(self.owner),
                    WM_KEYDOWN,
                    WPARAM(key.0 as usize),
                    LPARAM(1),
                )
            }
            .map_err(error)
        };
        let snapshot = || {
            if let Some(png) = &self.png {
                capture(hwnd, &png.with_extension(format!("{}.png", depth + 1)))?;
            }
            Ok::<_, String>(())
        };
        if depth == 0 && self.reopen.get() {
            self.root.set(menu);
            self.root_window.set(hwnd);
        } else if depth == 0 && !self.root.get().is_invalid() && self.root_window.get() != hwnd {
            return Err("折叠后原生根窗口已改变".into());
        }
        let Some(&pos) = self.positions.get(depth) else {
            snapshot()?;
            self.finished.set(true);
            if self.escape {
                return key(VK_ESCAPE);
            }
            return unsafe { EndMenu() }.map_err(error);
        };
        // GetMenuState packs a popup's child count into the high byte,
        // where a count of 8–15 can be mistaken for MF_SEPARATOR.
        let mut item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_STATE | MIIM_FTYPE | MIIM_SUBMENU,
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(menu, pos as u32, true, &mut item) }.map_err(error)?;
        if item.fType.contains(MFT_SEPARATOR) || item.fState.0 & (MFS_GRAYED | MFS_DISABLED).0 != 0
        {
            return Err("预期位置不可用".into());
        }
        if !item.fState.contains(MFS_HILITE) {
            return key(VK_DOWN);
        }
        if depth == 0
            && let Some(check) = &self.check_root
        {
            check(menu, item.hSubMenu)?;
        }
        if depth == 1 && self.reopen.replace(false) {
            if let Some(png) = &self.png {
                capture(hwnd, &png.with_extension("first.png"))?;
            }
            self.depth.set(0);
            self.menu.set(self.root.get());
            return key(VK_LEFT);
        }
        snapshot()?;
        let child = item.hSubMenu;
        if !child.is_invalid() {
            self.depth.set(depth + 1);
            self.menu.set(child);
            return key(VK_RIGHT);
        }
        if self.positions.len() != depth + 1 || self.finished.replace(true) {
            return Err("预期路径并未指向唯一命令".into());
        }
        key(VK_RETURN)
    }
}

pub(super) fn message(owner: HWND, msg: u32, w: WPARAM) {
    let Some(test) = ROUTE.with_borrow(Clone::clone).filter(|p| p.owner == owner) else {
        return;
    };
    if msg == WM_INITMENUPOPUP && test.menu.get().is_invalid() {
        test.menu.set(HMENU(w.0 as _));
    }
    if msg == WM_TIMER
        && w.0 == STEP
        && let Err(e) = test.tick()
    {
        test.failure.replace(Some(e));
        let _ = unsafe { EndMenu() };
    }
}

pub(in crate::menu) fn drive<T>(
    owner: HWND,
    positions: &[usize],
    png: &Path,
    show: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    drive_popup(owner, positions, png, false, false, show)
}

pub(super) fn drive_popup<T>(
    owner: HWND,
    positions: &[usize],
    png: &Path,
    escape: bool,
    reopen: bool,
    show: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    drive_with_capture(owner, positions, Some(png), escape, reopen, show)
}

pub(in crate::menu) fn drive_with_capture<T>(
    owner: HWND,
    positions: &[usize],
    png: Option<&Path>,
    escape: bool,
    reopen: bool,
    show: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    drive_checked(owner, positions, png, escape, reopen, None, show)
}

pub(in crate::menu) fn drive_checked<T, E: From<String> + From<&'static str>>(
    owner: HWND,
    positions: &[usize],
    png: Option<&Path>,
    escape: bool,
    reopen: bool,
    check_root: Option<RootCheck>,
    show: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    assert!(crate::session::isolated());
    let test = Rc::new(Route {
        check_root,
        reopen: Cell::new(reopen),
        root: Cell::default(),
        root_window: Cell::default(),
        escape,
        owner,
        positions: positions.to_vec(),
        png: png.map(Path::to_owned),
        start: Instant::now(),
        menu: Cell::default(),
        depth: Cell::default(),
        finished: Cell::default(),
        failure: RefCell::default(),
    });
    if unsafe { SetTimer(Some(owner), STEP, 35, None) } == 0 {
        return Err("未能创建私有菜单计时器".into());
    }
    ROUTE.replace(Some(test.clone()));
    let result = show();
    ROUTE.take();
    unsafe { KillTimer(Some(owner), STEP) }.map_err(error)?;
    if let Some(error) = test.failure.take() {
        return Err(error.into());
    }
    let selected = result?;
    assert!(test.finished.get());
    Ok(selected)
}
