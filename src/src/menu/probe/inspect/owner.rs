//! Observe only the first level of a real popup. Both arms have the same
//! flags and no application-added rows. A timer callback on the Rust window,
//! not the target WndProc, observes and cancels the owning STA's menu.
use super::*;
use windows::Win32::System::Threading::GetCurrentProcessId;

const FLAGS: TRACK_POPUP_MENU_FLAGS =
    TRACK_POPUP_MENU_FLAGS(TPM_NONOTIFY.0 | TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0);

fn gui_info() -> AppResult<GUITHREADINFO> {
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as _,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut gui) }.map_err(error)?;
    Ok(gui)
}

fn matches_window(hwnd: HWND, name: &str) -> bool {
    let mut class = [0; 64];
    let mut pid = 0;
    unsafe {
        if GetWindowThreadProcessId(hwnd, Some(&mut pid)) != GetCurrentThreadId()
            || pid != GetCurrentProcessId()
            || !IsWindowVisible(hwnd).as_bool()
        {
            return false;
        }
        let n = GetClassNameW(hwnd, &mut class) as usize;
        class[..n].iter().copied().eq(name.encode_utf16())
    }
}

struct Windows {
    outer: HWND,
    frame: HWND,
    view: HWND,
}

impl Windows {
    fn confirm(&self, owner: HWND) -> AppResult<&'static str> {
        if !crate::check::isolated()
            || !matches_window(self.outer, "RustIconLayer.Preview")
            || !matches_window(self.view, "SHELLDLL_DefView")
            || !matches_window(self.frame, "ExplorerBrowserControl")
            || unsafe { GetParent(self.view) }.ok() != Some(self.frame)
            || unsafe { GetParent(self.frame) }.ok() != Some(self.outer)
            || unsafe { GetAncestor(self.view, GA_ROOTOWNER) } != self.outer
        {
            return Err("无法确认同 STA 的隔离窗口链".into());
        }
        if owner == self.outer {
            Ok("RustIconLayer.Preview")
        } else if owner == self.view {
            Ok("SHELLDLL_DefView")
        } else {
            Err("菜单 owner 不是本次外窗或活动视图".into())
        }
    }
}

struct Receipt {
    popup: HWND,
    bound: HMENU,
    actual: HWND,
    class: &'static str,
    rows: String,
}

struct Watch {
    windows: Windows,
    case: String,
    menu: HMENU,
    timer: usize,
    began: Instant,
    busy: Cell<bool>,
    result: RefCell<Option<AppResult<Receipt>>>,
}

thread_local! {
    static WATCH: RefCell<Option<Rc<Watch>>> = const { RefCell::new(None) };
    // Distinct IDs also reject late WM_TIMER from a preceding arm.
    static NEXT: Cell<usize> = const { Cell::new(0x5350) };
}

impl Watch {
    fn sample(&self) -> AppResult<Option<Receipt>> {
        let gui = gui_info()?;
        if !gui.flags.contains(GUI_INMENUMODE) {
            return Ok(None);
        }
        let actual = gui.hwndMenuOwner;
        let class = self.windows.confirm(actual)?;
        let visible = windows();
        if visible.is_empty() {
            return Ok(None);
        }
        let &[popup] = visible.as_slice() else {
            return Err("不是唯一的可见首层系统菜单".into());
        };
        if !matches_window(popup, "#32768") {
            return Err("无法确认同一 STA 的首层菜单".into());
        }
        let bound = shape::handle(popup).ok_or("实际首层菜单句柄不可核验")?;
        let same = bound == self.menu;
        if !same {
            return Err("实际菜单与请求句柄或归属无法绑定".into());
        }
        let rows = shape::snapshot(&self.case, "popup", bound, Some(popup), same, None)?;
        Ok(Some(Receipt {
            popup,
            bound,
            actual,
            class,
            rows,
        }))
    }
}

unsafe extern "system" fn tick(hwnd: HWND, msg: u32, timer: usize, _: u32) {
    let Some(watch) = WATCH.with_borrow(Clone::clone) else {
        return;
    };
    if hwnd != watch.windows.outer
        || msg != WM_TIMER
        || timer != watch.timer
        || watch.busy.replace(true)
    {
        return;
    }
    // No input, message forwarding, COM calls or application callbacks here.
    let outcome = match watch.sample() {
        Ok(Some(r)) => Ok(r),
        Ok(None) if watch.began.elapsed() < Duration::from_secs(3) => {
            watch.busy.set(false);
            return;
        }
        Ok(None) => Err("未取得系统菜单实窗回执".into()),
        Err(e) => Err(e),
    };
    let stop = unsafe { EndMenu() }.map_err(error);
    watch.result.replace(Some(stop.and(outcome)));
}

pub(crate) fn owner_popup(
    req: &Request<'_>,
    context: IContextMenu,
    outer: HWND,
    child: HWND,
    case: &str,
    validate: &dyn Fn() -> AppResult<()>,
    inspect: impl FnOnce(HMENU, u32, &IContextMenu) -> AppResult<()>,
) -> AppResult<()> {
    if !crate::check::isolated()
        || req.mode != Mode::Native
        || req.layer
        || req.keys.ctrl
        || req.keys.shift
        || WATCH.with_borrow(Option::is_some)
        || CHECK.with_borrow(Option::is_some)
        || ROUTE.with_borrow(Option::is_some)
    {
        return Err("仅可在独立的只观察会话中对照 owner".into());
    }
    validate()?;
    let windows = Windows {
        outer,
        frame: unsafe { GetParent(child) }.map_err(error)?,
        view: child,
    };
    let requested = windows.confirm(req.owner)?;
    let native = Native::query(req, context)?;
    validate()?;
    let menu = native.popup.0;
    inspect(menu, native.count, &native.context)?;
    validate()?;
    windows.confirm(req.owner)?;
    let timer = NEXT.get();
    NEXT.set(timer + 1);
    let watch = Rc::new(Watch {
        windows,
        case: case.to_owned(),
        menu,
        timer,
        began: Instant::now(),
        busy: Cell::new(false),
        result: RefCell::new(None),
    });
    if unsafe { SetTimer(Some(outer), timer, 100, Some(tick)) } == 0 {
        return Err("无法创建外窗菜单观察定时器".into());
    }
    WATCH.set(Some(watch.clone()));
    let result = unsafe { TrackPopupMenuEx(menu, FLAGS.0, req.at.x, req.at.y, req.owner, None) }.0;
    WATCH.take();
    unsafe { KillTimer(Some(outer), timer) }.map_err(error)?;
    if result != 0 {
        return Err("拒绝执行意外返回的菜单命令".into());
    }
    let r = watch.result.take().ok_or("菜单返回但没有取得回执")??;
    watch.windows.confirm(r.actual)?;
    validate()?;
    println!("{}", r.rows);
    println!(
        r#"{{"case":"{case}","passed_owner":{},"passed_class":"{requested}","observed_owner":{},"observed_class":"{}","owner_same":{},"popup":{},"bound_hmenu":{},"track_flags":{},"end_menu":true,"returned":0,"app_forwarding":false}}"#,
        req.owner.0 as usize,
        r.actual.0 as usize,
        r.class,
        r.actual == req.owner,
        r.popup.0 as usize,
        r.bound.0 as usize,
        FLAGS.0
    );
    Ok(())
}
