//! Observe the native #32768 windows on our *own UI thread*. Drive a popup
//! by posting menu navigation keys only to its owner. Never send system input.
use super::*;
#[cfg(test)]
pub(super) mod grouped;
mod inspect;
pub(crate) mod integration;
mod source;
use crate::pixels::Dib;
pub(crate) use inspect::owner::owner_popup;
pub(crate) use source::compare;
use std::{
    cell::Cell,
    ffi::OsString,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow},
        System::Threading::GetCurrentThreadId,
        UI::Input::KeyboardAndMouse::*,
    },
    core::{BOOL, PSTR},
};

const TIMER: usize = 0x5153;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Action {
    Cancel,
    #[cfg(test)]
    ObserveManagement,
    Observe,
    View {
        new_items: bool,
    },
    Expand,
    ExpandFile,
    Switch(Mode),
    File(crate::operations::Command),
    Open {
        shift: bool,
    },
    Replace(PathBuf),
    Hide(HWND),
}

thread_local! {
    static CHECK: RefCell<Option<Rc<Test>>> = const { RefCell::new(None) };
    static SESSIONS: RefCell<Option<Vec<Observation>>> = const { RefCell::new(None) };
}
struct Observation {
    mode: Mode,
    source: &'static str,
    provider: &'static str,
    items: Vec<OsString>,
    extended: bool,
    complete: bool,
}
pub(super) fn record(req: &Request, report: &Report, ok: bool) {
    SESSIONS.with_borrow_mut(|active| {
        if let Some(log) = active {
            log.push(Observation {
                mode: req.mode,
                source: report.source,
                provider: report.provider,
                items: req.items.iter().map(|i| i.source.clone()).collect(),
                extended: report.flags & CMF_EXTENDEDVERBS != 0,
                complete: ok
                    && report.count == 0
                    && report.rows > 0
                    && (report.flags & CMF_ITEMMENU != 0) != req.items.is_empty(),
            });
        }
    });
}

/// A PNG is not proof that the intended session completed. Compare
/// identities (including virtual and shortcut objects), not display names.
pub fn cancelled(
    mode: Mode,
    items: &[OsString],
    shift: bool,
    trigger: impl FnOnce() -> AppResult<()>,
) -> AppResult<&'static str> {
    SESSIONS.replace(Some(vec![]));
    let result = trigger();
    let sessions = SESSIONS.take().unwrap();
    result?;
    let [observed] = sessions.as_slice() else {
        return Err("未观察到唯一的菜单会话".into());
    };
    let provider = match mode {
        Mode::Native => "system_classic",
        Mode::Builtin => "builtin",
        Mode::Custom => "custom",
    };
    if !observed.complete
        || observed.mode != mode
        || observed.provider != provider
        || observed.items != items
        || observed.extended != shift
    {
        return Err("菜单上下文、修饰键、呈现方或取消结果与预期不同".into());
    }
    Ok(observed.source)
}
#[derive(Clone)]
struct Plan {
    expected: Option<&'static str>,
    png: PathBuf,
    rename: Option<String>,
}
thread_local! {
    static PLAN:RefCell<Option<Plan>> = const{RefCell::new(None)};
}
pub fn drive<T>(
    dir: &Path,
    name: &str,
    expected: Option<&'static str>,
    rename: Option<&str>,
    trigger: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    let plan = Plan {
        expected,
        png: dir.join(format!("{name}.png")),
        rename: rename.map(String::from),
    };
    PLAN.replace(Some(plan));
    let result = trigger();
    PLAN.take();
    result
}
pub(super) fn plan() -> Option<(Option<&'static str>, PathBuf)> {
    PLAN.with_borrow(|p| p.as_ref().map(|p| (p.expected, p.png.clone())))
}
pub fn rename() -> Option<(Option<String>, PathBuf)> {
    PLAN.with_borrow(|p| {
        p.as_ref()
            .map(|p| (p.rename.clone(), p.png.with_extension("rename.png")))
    })
}
pub fn outside_press() -> Option<(u32, LPARAM)> {
    let (tag, _) = plan()?;
    outside(tag?)
}
pub fn outside(tag: &str) -> Option<(u32, LPARAM)> {
    // Two cancel cases. Coordinates deliberately outside every icon; the
    // message is sent only to our isolated preview, never system input.
    let down = match tag {
        "xml" => WM_LBUTTONDOWN,
        "log" => WM_LBUTTONDBLCLK,
        _ => return None,
    };
    Some((down, LPARAM(0xfffa_fffau32 as isize)))
}
pub(super) fn evidence() -> String {
    let native = CHECK.with_borrow(|p| {
        p.as_ref()
            .filter(|t| !matches!(t.action, Action::Observe | Action::View { .. }))
            .map(|t| t.path.with_extension("png"))
    });
    native
        .or_else(|| plan().map(|v| v.1))
        .filter(|path| path.is_file())
        .map(|p| crate::fixture::evidence(&p))
        .unwrap_or_default()
}
pub(super) fn permit(choice: Choice) -> AppResult<()> {
    if integration::active() {
        return if matches!(choice,Choice::Application(action) if integration::permit(action)) {
            Ok(())
        } else {
            Err("菜单集成检查拒绝非预定的桌面操作".into())
        };
    }
    let planned = plan().is_some_and(|(tag, _)| tag == Some(choice.tag()));
    let ok = match choice {
        Choice::Native {
            verb: "system_verb",
            ..
        } => CHECK.with_borrow(|p| {
            p.as_ref()
                .is_some_and(|p| matches!(p.action, Action::Open { .. }))
        }),
        Choice::Application(crate::menu::Action::File(cmd)) => {
            planned
                || CHECK.with_borrow(|p| {
                    p.as_ref()
                        .is_some_and(|test| test.action == Action::File(cmd))
                })
        }
        Choice::Native { verb: "open", .. } | Choice::Application(_) => planned,
        Choice::Switch(mode) => {
            planned
                || CHECK
                    .with_borrow(|p| p.as_ref().is_some_and(|p| p.action == Action::Switch(mode)))
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err("隔离检查拒绝非预定命令".into())
    }
}

struct Test {
    action: Action,
    path: PathBuf,
    owner: HWND,
    start: Instant,
    root: Cell<HMENU>,
    arrange: Cell<HMENU>,
    selector: Cell<HMENU>,
    shared: Cell<i32>,
    shown: Cell<HMENU>,
    at: Cell<POINT>,
    child: Cell<HMENU>,
    submenu: Cell<u32>,
    selected: Cell<Option<(u32, bool)>>,
    default: Cell<u32>,
    saved: Cell<Option<HWND>>,
    expanded: Cell<bool>,
    started: Cell<bool>,
    finished: Cell<bool>,
    failure: RefCell<Option<String>>,
}

pub(crate) fn canonical(menu: &IContextMenu, offset: u32) -> Option<&'static str> {
    catalog::verb(menu, offset)
}

pub(crate) fn label(text: &str) -> &'static str {
    inspect::token(text)
}

/// Same real popup and message forwarding as production, but no route to
/// dispatch. Read the Shell-owned rows before the application adds its mode.
pub(crate) fn view_popup(
    req: &Request<'_>,
    context: IContextMenu,
    dir: &Path,
    case: &str,
    validate: &dyn Fn() -> AppResult<()>,
    inspect: impl FnOnce(HMENU, u32, &IContextMenu) -> AppResult<()>,
) -> AppResult<()> {
    if !crate::check::isolated()
        || req.mode != Mode::Native
        || req.layer
        || req.keys.ctrl
        || req.keys.shift
    {
        return Err("仅允许无修饰键的隔离预览观测".into());
    }
    validate()?;
    let native = Native::query(req, context)?;
    validate()?;
    inspect(native.popup.0, native.count, &native.context)?;
    let action = Action::View {
        new_items: req.items.is_empty(),
    };
    exercise(req.owner, dir, case, action, || {
        if native.track(req, None, validate)?.is_some() {
            return Err("视图观测拒绝菜单命令".into());
        }
        validate()
    })
}

pub fn exercise(
    owner: HWND,
    dir: &Path,
    name: &str,
    action: Action,
    trigger: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    let test = Rc::new(Test {
        action,
        path: dir.join(name),
        owner,
        start: Instant::now(),
        root: Cell::default(),
        arrange: Cell::default(),
        selector: Cell::default(),
        shared: Cell::default(),
        shown: Cell::default(),
        at: Cell::default(),
        child: Cell::default(),
        submenu: Cell::default(),
        selected: Cell::default(),
        default: Cell::default(),
        saved: Cell::default(),
        expanded: Cell::default(),
        started: Cell::default(),
        finished: Cell::default(),
        failure: RefCell::default(),
    });
    let mut before = [0; 256];
    unsafe { GetKeyboardState(&mut before) }.map_err(error)?;
    CHECK.replace(Some(test.clone()));
    let result = trigger();
    CHECK.take();
    unsafe { SetKeyboardState(&before) }.map_err(error)?;
    result?;
    if let Some(reason) = test.failure.take() {
        return Err(reason);
    }
    if test.saved.get().is_none() || !test.finished.get() {
        return Err(format!("{name}: 未观察到完整的原生菜单交互"));
    }
    println!("PASS native popup {name}: {:?}", test.action);
    Ok(())
}

fn windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, arg: LPARAM) -> BOOL {
        let mut class = [0u16; 32];
        unsafe {
            let n = GetClassNameW(hwnd, &mut class);
            if class[..n as usize]
                .iter()
                .copied()
                .eq("#32768".encode_utf16())
                && IsWindowVisible(hwnd).as_bool()
            {
                (*(arg.0 as *mut Vec<HWND>)).push(hwnd);
            }
        }
        true.into()
    }
    let mut out = Vec::new();
    unsafe {
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(collect),
            LPARAM((&raw mut out) as _),
        );
    }
    out
}

fn capture(hwnd: HWND, path: &Path) -> AppResult<()> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.map_err(error)?;
    let mut dib = Dib::new(r.right - r.left, r.bottom - r.top)?;
    unsafe {
        SendMessageW(
            hwnd,
            WM_PRINT,
            Some(WPARAM(dib.dc.0 as _)),
            Some(LPARAM((PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as _)),
        );
    }
    let image = dib.image();
    if image.data.iter().all(|&px| px == image.data[0]) {
        return Err("原生菜单未绘制到自己的 WM_PRINT 缓冲区".into());
    }
    println!(
        "popup hwnd={hwnd:?} rect={r:?} png={}",
        crate::fixture::evidence(path)
    );
    image.save(path)
}

impl Test {
    fn key(&self, key: VIRTUAL_KEY) -> AppResult<()> {
        unsafe {
            PostMessageW(
                Some(self.owner),
                WM_KEYDOWN,
                WPARAM(key.0 as usize),
                LPARAM(1),
            )
        }
        .map_err(error)
    }

    fn tick(&self) -> AppResult<()> {
        if self.start.elapsed() > Duration::from_secs(6) {
            return Err(format!(
                "原生菜单交互超时：{:?}, selection={:?}, child={:?}",
                self.action,
                self.selected.get(),
                self.child.get()
            ));
        }
        let visible = windows();
        if let Action::View { new_items } = self.action {
            return self.observe_shape(&visible, new_items);
        }
        if self.saved.get().is_none() {
            let Some(&hwnd) = visible.first() else {
                return Ok(());
            };
            if unsafe {
                MonitorFromPoint(self.at.get(), MONITOR_DEFAULTTONEAREST)
                    != MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            } {
                return Err("原生菜单与触发点跨屏错位".into());
            }
            if self.action != Action::Observe {
                capture(hwnd, &self.path.with_extension("png"))?;
            }
            self.saved.set(Some(hwnd));
            if let Action::Hide(layer) = self.action {
                unsafe {
                    let _ = ShowWindow(layer, SW_HIDE);
                }
            }
        }
        if matches!(self.action, Action::Hide(_)) {
            return Ok(());
        }
        if matches!(self.action, Action::Cancel | Action::Observe) {
            return unsafe { EndMenu() }.map_err(error);
        }
        #[cfg(test)]
        if self.action == Action::ObserveManagement {
            // Inspect the application-owned final group only. Its position
            // is known after WM_INITMENUPOPUP applied the visibility policy.
            let root = self.root.get();
            let last = unsafe { GetMenuItemCount(Some(root)) } - 1;
            let group = unsafe { GetSubMenu(root, last) };
            if group.is_invalid()
                || !(0..unsafe { GetMenuItemCount(Some(group)) })
                    .any(|i| unsafe { GetSubMenu(group, i) } == self.selector.get())
            {
                return Err("根菜单末尾不是桌面管理".into());
            }
            if self.child.get().is_invalid() {
                if !self.started.replace(true) {
                    return self.key(VK_END);
                }
                // As in the mode switch probe, some hosts enter keyboard
                // navigation only on the first arrow key, not on End.
                let state = unsafe { GetMenuState(root, last as u32, MF_BYPOSITION) };
                if state != u32::MAX && state & MF_HILITE.0 != 0 {
                    println!(
                        "management position={last} highlighted=true selection={:?}",
                        self.selected.get()
                    );
                    return self.key(VK_RIGHT);
                }
                return self.key(VK_DOWN);
            }
            if self.child.get() != group {
                return Err("拒绝展开非桌面管理子菜单".into());
            }
            if let Some(&popup) = visible
                .iter()
                .find(|&&w| inspect::popup_handle(w) == Some(group))
            {
                capture(popup, &self.path.with_extension("submenu.png"))?;
                self.expanded.set(true);
                return unsafe { EndMenu() }.map_err(error);
            }
            return Ok(());
        }
        if !self.started.replace(true) {
            return self.key(if matches!(self.action, Action::Switch(_)) {
                VK_END
            } else {
                VK_HOME
            });
        }
        if let Action::Switch(mode) = self.action {
            let child = self.child.get();
            if child.is_invalid() {
                if self.selected.get() != Some((self.submenu.get(), true)) {
                    return self.key(VK_DOWN);
                }
                return self.key(VK_RIGHT);
            }
            let management = unsafe { GetSubMenu(self.root.get(), self.submenu.get() as i32) };
            let selector = self.selector.get();
            if child == management {
                let index = (0..unsafe { GetMenuItemCount(Some(child)) })
                    .find(|&i| unsafe { GetSubMenu(child, i) } == selector)
                    .ok_or("菜单样式未挂接到桌面管理")?;
                return self.key(if self.selected.get() == Some((index as u32, true)) {
                    VK_RIGHT
                } else {
                    VK_DOWN
                });
            }
            if child != selector {
                return Err("检查拒绝访问错误的子菜单".into());
            }
            let Some((id, false)) = self.selected.get() else {
                return self.key(VK_HOME);
            };
            if mode::from_selector_id(id) != Some(mode) {
                return self.key(VK_DOWN);
            }
            if !self.expanded.replace(true) {
                let popup = visible
                    .iter()
                    .find(|&&w| inspect::popup_handle(w) == Some(selector))
                    .ok_or("无模式菜单窗口")?;
                capture(*popup, &self.path.with_extension("submenu.png"))?;
            }
            return self.key(VK_RETURN);
        }
        if matches!(self.action, Action::Expand | Action::ExpandFile) {
            let child = self.child.get();
            if !child.is_invalid()
                && child == unsafe { GetSubMenu(self.root.get(), self.submenu.get() as i32) }
                && visible.len() >= 2
                && unsafe { GetMenuItemCount(Some(child)) } > 0
            {
                println!("native submenu: {child:?}, items={}", unsafe {
                    GetMenuItemCount(Some(child))
                });
                let hwnd = visible
                    .iter()
                    .find(|&&w| Some(w) != self.saved.get())
                    .ok_or("无子菜单窗口")?;
                if self.action == Action::Expand {
                    capture(*hwnd, &self.path.with_extension("submenu.png"))?;
                } else {
                    println!(
                        "PASS live file submenu: enumerated and expanded, no capture or invocation"
                    );
                }
                self.expanded.set(true);
                return unsafe { EndMenu() }.map_err(error);
            }
            if self.selected.get() == Some((self.submenu.get(), true)) {
                return self.key(VK_RIGHT);
            }
        } else if matches!(
            self.action,
            Action::Open { .. } | Action::Replace(_) | Action::File(_)
        ) && self.selected.get() == Some((self.default.get(), false))
        {
            if let Action::Replace(original) = &self.action {
                let backup = self.path.with_extension("original.lnk");
                std::fs::rename(original, &backup).map_err(|e| e.to_string())?;
                std::fs::copy(&backup, original).map_err(|e| e.to_string())?;
            }
            let mut keys = [0u8; 256];
            unsafe {
                GetKeyboardState(&mut keys).map_err(error)?;
                keys[VK_SHIFT.0 as usize] = if matches!(self.action, Action::Open { shift: true }) {
                    128
                } else {
                    0
                };
                keys[VK_CONTROL.0 as usize] = 0;
                SetKeyboardState(&keys).map_err(error)?;
            }
            return self.key(VK_RETURN);
        }
        self.key(VK_DOWN)
    }
}

pub(super) fn message(owner: HWND, msg: u32, w: WPARAM, l: LPARAM) {
    #[cfg(test)]
    grouped::message(owner, msg, w);
    let Some(test) = CHECK.with_borrow(Clone::clone).filter(|p| p.owner == owner) else {
        return;
    };
    match msg {
        WM_MENUSELECT
            if l.0 == test.root.get().0 as isize
                || (matches!(test.action, Action::View { .. })
                    && l.0 == test.shown.get().0 as isize)
                || (matches!(test.action, Action::Switch(_))
                    && l.0 == test.child.get().0 as isize) =>
        {
            test.selected.set(Some((
                w.0 as u32 & 65535,
                (w.0 >> 16) as u32 & MF_POPUP.0 != 0,
            )));
        }
        WM_INITMENUPOPUP if w.0 != test.root.get().0 as usize => {
            test.child.set(HMENU(w.0 as _));
        }
        WM_TIMER if w.0 == TIMER => {
            if let Err(e) = test.tick() {
                test.failure.replace(Some(e));
                unsafe {
                    let _ = EndMenu();
                }
            }
        }
        _ => {}
    }
}

pub(super) fn start(
    owner: HWND,
    native: &Native,
    at: POINT,
    selector: HMENU,
    shared_tail: bool,
    controls: Option<&files::Session>,
) -> AppResult<()> {
    let Some(test) = CHECK.with_borrow(Clone::clone).filter(|p| p.owner == owner) else {
        return Ok(());
    };
    let (root, context, flags) = (native.popup.0, &native.context, native.flags);
    test.root.set(root);
    test.selector.set(selector);
    if let Some(layout) = &native.layout {
        test.arrange.set(layout.arrange);
    }
    test.shared.set(i32::from(shared_tail));
    test.at.set(at);
    unsafe {
        let count = GetMenuItemCount(Some(root));
        let subs = (0..count)
            .filter(|i| !GetSubMenu(root, *i).is_invalid())
            .count();
        // The last submenu belongs to us, never count it as a dynamic
        // extension or substitute it for an unavailable Shell submenu.
        let system_count = count.saturating_sub(2);
        if matches!(test.action, Action::View { .. }) {
            test.initial()?;
        }
        if let Action::File(cmd) = test.action {
            test.default.set(
                controls
                    .and_then(|f| f.id(cmd))
                    .ok_or("未发现指定的受控文件命令")?,
            );
        } else if let Action::Switch(mode) = test.action {
            let index = (count - 1) as u32;
            let child = GetSubMenu(root, index as i32);
            if !(0..GetMenuItemCount(Some(child))).any(|i| GetSubMenu(child, i) == selector) {
                return Err("桌面管理不含菜单样式".into());
            }
            let command = (0..GetMenuItemCount(Some(selector)))
                .map(|i| GetMenuItemID(selector, i))
                .find(|&id| mode::from_selector_id(id) == Some(mode))
                .ok_or("无模式命令")?;
            test.submenu.set(index);
            test.default.set(command);
        } else if test.action == Action::ExpandFile {
            let index = (0..system_count)
                .find(|&i| !GetSubMenu(root, i).is_invalid())
                .ok_or("无可展开的文件子菜单")?;
            test.submenu.set(index as u32);
        } else if test.action == Action::Expand {
            let start = 0;
            let preferred = (start..system_count)
                .rev()
                .find(|i| {
                    let mut label = [0u16; 128];
                    let n = GetMenuStringW(root, *i as u32, Some(&mut label), MF_BYPOSITION);
                    let name = String::from_utf16_lossy(&label[..n as usize]);
                    !GetSubMenu(root, *i).is_invalid()
                        && (name.contains("新建") || name.to_lowercase().contains("new"))
                })
                .or_else(|| {
                    (start..system_count)
                        .rev()
                        .find(|i| !GetSubMenu(root, *i).is_invalid())
                });
            test.submenu
                .set(preferred.ok_or("无可展开的背景子菜单")? as u32);
        }
        let v2 = context.cast::<IContextMenu2>().is_ok();
        let v3 = context.cast::<IContextMenu3>().is_ok();
        println!("menu at={at:?} flags=0x{flags:x} count={count} submenus={subs} v2={v2} v3={v3}");
        if count <= 0 || (test.action == Action::Expand && subs == 0) {
            return Err("Shell 未提供预期的菜单内容".into());
        }
        if matches!(test.action, Action::Open { .. } | Action::Replace(_)) {
            let command = GetMenuDefaultItem(root, 0, GET_MENU_DEFAULT_ITEM_FLAGS(0));
            let id = command
                .checked_sub(FIRST)
                .filter(|&id| id < LAST)
                .ok_or("无默认菜单命令")?;
            let mut verb = [0u16; 128];
            context
                .GetCommandString(
                    id as usize,
                    GCS_VERBW,
                    None,
                    PSTR(verb.as_mut_ptr().cast()),
                    verb.len() as u32,
                )
                .map_err(error)?;
            let name =
                String::from_utf16_lossy(verb.split(|ch| *ch == 0).next().unwrap_or_default());
            if !name.eq_ignore_ascii_case("open") {
                return Err(format!("隔离验收仅允许打开自己的接收器，拒绝 {name}"));
            }
            test.default.set(command);
        }
        if SetTimer(
            Some(owner),
            TIMER,
            if matches!(test.action, Action::File(_)) {
                35
            } else {
                100
            },
            None,
        ) == 0
        {
            return Err("无法安装菜单验收计时器".into());
        }
    }
    Ok(())
}

pub(super) fn finish(owner: HWND, id: u32) -> AppResult<()> {
    let Some(test) = CHECK.with_borrow(Clone::clone).filter(|p| p.owner == owner) else {
        return Ok(());
    };
    unsafe {
        let _ = KillTimer(Some(owner), TIMER);
    }
    if let Some(reason) = test.failure.take() {
        return Err(reason);
    }
    let expected = if matches!(
        test.action,
        Action::Open { .. } | Action::Replace(_) | Action::Switch(_) | Action::File(_)
    ) {
        test.default.get()
    } else {
        0
    };
    #[cfg(test)]
    if test.action == Action::ObserveManagement && !test.expanded.get() {
        return Err("未观察到桌面管理弹窗".into());
    }
    if id != expected
        || (matches!(
            test.action,
            Action::Expand | Action::ExpandFile | Action::Switch(_) | Action::View { .. }
        ) && !test.expanded.get())
    {
        return Err(format!(
            "隔离原生菜单返回意外命令，拒绝执行：{id}，期望 {expected}"
        ));
    }
    test.finished.set(true);
    Ok(())
}

pub(super) fn command(owner: HWND, mask: u32) -> AppResult<()> {
    let Some(test) = CHECK.with_borrow(Clone::clone).filter(|p| p.owner == owner) else {
        return Ok(());
    };
    let Action::Open { shift } = test.action else {
        return Err("验收期间不允许执行此命令".into());
    };
    if (mask & CMIC_MASK_SHIFT_DOWN != 0) != shift || mask & CMIC_MASK_CONTROL_DOWN != 0 {
        return Err(format!(
            "调用时修饰键错误：期望 Shift={shift}，实际 mask={mask:x}"
        ));
    }
    println!("InvokeCommand: Shift={shift}, mask=0x{mask:x}");
    Ok(())
}

pub(super) fn verify_history(shell: &Native, controls: &files::Session) -> AppResult<()> {
    use crate::operations::Command::{Redo, Undo};
    if !crate::check::operations::active() {
        return Ok(());
    }
    let root = shell.popup.0;
    let count = unsafe { GetMenuItemCount(Some(root)) };
    let mut observed = [0usize; 5];
    let mut foreign = 0;
    for pos in 0..count {
        let id = unsafe { GetMenuItemID(root, pos) };
        if shell
            .offset(id)
            .ok()
            .and_then(|offset| catalog::canonical(&shell.context, offset))
            .is_some_and(|verb| matches!(verb.as_str(), "undo" | "redo"))
        {
            foreign += 1
        }
        // Inspect captions only as displayed output. Never identify a verb by text.
        let mut text = [0u16; 512];
        let n = unsafe { GetMenuStringW(root, pos as u32, Some(&mut text), MF_BYPOSITION) };
        let shown = String::from_utf16_lossy(&text[..n.max(0) as usize]).to_ascii_lowercase();
        for (i, needle) in ["ctrl+z", "ctrl+y", "(&u)", "(&d)", "(&r)"]
            .iter()
            .enumerate()
        {
            observed[i] += usize::from(shown.contains(needle));
        }
    }
    let u = usize::from(controls.id(Undo).is_some());
    let r = usize::from(controls.id(Redo).is_some());
    let fallback = shell.preview.is_none();
    println!(
        r#"{{"native_history":true,"fallback":{fallback},"foreign":{foreign},"expected":[{u},{r}],"z_y_u_d_r":{observed:?}}}"#
    );
    if count <= 0
        || foreign != 0
        || observed[..2] != [u, r]
        || observed[2] > 1
        || observed[3] > 1
        || observed[4] > 1
        || (u == 1 && observed[2] != 1)
        || (r == 1 && observed[3] != 1)
        || fallback != crate::check::operations::force_folder()
    {
        return Err("历史菜单存在重复、外部命令或来源偏差".into());
    }
    Ok(())
}
