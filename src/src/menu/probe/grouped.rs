//! Private STA only. Follow positions from the projected tree, not captions
//! or command IDs. No shell command is dispatched by this driver.
use super::*;

const STEP: usize = 0x5254;
struct Route {
    owner: HWND,
    menu: Cell<HMENU>,
    positions: Vec<usize>,
    depth: Cell<usize>,
    png: PathBuf,
    start: Instant,
    finished: Cell<bool>,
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
        let png = self.png.with_extension(format!("{}.png", depth + 1));
        let Some(&pos) = self.positions.get(depth) else {
            capture(hwnd, &png)?;
            self.finished.set(true);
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
        capture(hwnd, &png)?;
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
    assert!(crate::check::isolated());
    let test = Rc::new(Route {
        owner,
        positions: positions.to_vec(),
        png: png.into(),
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
        return Err(error);
    }
    let selected = result?;
    assert!(test.finished.get());
    Ok(selected)
}
