//! Own HWNDs and fresh, program-created files only. Do not open an unknown
//! registered application, Explorer or a virtual folder to test its default.
use super::*;
use crate::{
    failure::HostError,
    fixture::{self, ShellSamples as Fixture, shortcut},
    menu,
    shell::{self, error},
};
use std::{ffi::OsString, fs, os::windows::ffi::OsStringExt};
use windows::{
    Win32::{
        System::Com::*,
        UI::{Input::KeyboardAndMouse::*, Shell::*},
    },
    core::GUID,
};

pub(super) const EXE: usize = 0;
pub(super) const LINK: usize = 1;
pub(super) const FILE: usize = 2;
pub(super) const OTHER: usize = 3;
pub(super) const FOLDER: usize = 4;
pub(super) const COMPUTER: usize = 5;
pub(super) const BIN: usize = 6;
const BROKEN: usize = 7;

fn special(id: &GUID, name: &str) -> AppResult<Item> {
    unsafe {
        let obj: IShellItem = SHGetKnownFolderItem(id, KF_FLAG_DEFAULT, None).map_err(error)?;
        let text = obj
            .GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
            .map_err(error)?;
        let source = OsString::from_wide(text.as_wide());
        CoTaskMemFree(Some(text.0.cast()));
        Ok(Item {
            name: name.into(),
            source,
        })
    }
}

pub(super) fn io(e: std::io::Error) -> String {
    e.to_string()
}

impl Fixture {
    pub(super) fn new() -> AppResult<Self> {
        let mut sample = Self::create(false)?;
        let broken = sample.dir.join("失效链接.lnk");
        shortcut(&broken, &sample.dir.join("absent.exe"), &sample.folder)?;
        sample.items.extend([
            special(&FOLDERID_ComputerFolder, "此电脑")?,
            special(&FOLDERID_RecycleBinFolder, "回收站")?,
            Item {
                name: "失效链接.lnk".into(),
                source: broken.into_os_string(),
            },
        ]);
        Ok(sample)
    }

    pub fn verify(&self, label: &str, via_link: bool, paths: &[OsString]) -> AppResult<()> {
        let mut args = Vec::new();
        if via_link {
            args.extend([OsString::from("--启动"), OsString::from("带 空格")]);
        }
        args.extend_from_slice(paths);
        self.verify_report(label, &args, via_link.then_some(self.folder.as_path()))
    }

    fn verify_report(&self, label: &str, args: &[OsString], cwd: Option<&Path>) -> AppResult<()> {
        fixture::verify(&self.report, args, cwd)?;
        fs::rename(&self.report, self.folder.join(format!("{label}.utf16"))).map_err(io)?;
        println!("PASS {label}: real recipient, {} arguments", args.len());
        Ok(())
    }

    pub(super) fn probe(&self) -> AppResult<Probe<'_>> {
        let window = Window::new(self.items.clone(), false)?;
        println!(
            "Shell single click = {}",
            window.state.borrow().single_click
        );
        window.state.borrow_mut().single_click = false;
        Ok(Probe {
            window,
            dir: &self.folder,
        })
    }
}

impl Probe<'_> {
    pub(super) fn no_error(&self) -> AppResult<()> {
        self.window.check_error()?;
        self.window
            .last_error
            .take()
            .map_or(Ok(()), |error| Err(error.into()))
    }

    pub(super) fn pump_until(&self, condition: impl Fn() -> bool) -> AppResult<()> {
        let deadline = Instant::now() + Duration::from_secs(6);
        while !condition() {
            let mut msg = MSG::default();
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            self.no_error()?;
            if Instant::now() > deadline {
                let current: Vec<_> = self
                    .window
                    .state
                    .borrow()
                    .items()
                    .iter()
                    .map(|i| i.name.clone())
                    .collect();
                return Err(format!(
                    "Shell 文件变更通知未在 6 秒内更新预览：{current:?}"
                ));
            }
            thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }

    fn double_click(&self, id: usize) {
        self.click(id, 0);
        let point = center(self.frame(id).icon);
        self.mouse(WM_LBUTTONDBLCLK, point, 1);
        self.mouse(WM_LBUTTONUP, point, 0);
    }
}

fn replace_and_restore(fixture: &Fixture, p: &Probe<'_>) -> AppResult<()> {
    // Replace the executable between the down and up of a double click.
    let exe = &fixture.items[EXE].source;
    let link = &fixture.items[LINK].source;
    let issued = p.window.state.borrow().bind(EXE);
    let identity = issued.version.ok_or("缺少原始接收器身份")?;
    verify!(issued.source == *exe && issued.valid());
    let original = fixture.folder.join("original.exe");
    let at = center(p.frame(EXE).icon);
    p.mouse(WM_LBUTTONDBLCLK, at, 1);
    verify!(p.selected() == [EXE] && p.frame(EXE).focused);
    fs::rename(exe, &original).map_err(io)?;
    fs::copy(&original, exe).map_err(io)?;
    p.mouse(WM_LBUTTONUP, at, 0);
    verify!(
        p.window
            .last_error
            .take()
            .is_some_and(|e| matches!(e, HostError::StaleItem(_)) && e.message().contains("已改变"))
            && !issued.valid()
            && !fixture.report.try_exists().map_err(io)?
            && unsafe { GetCapture() } != p.window.hwnd
    );
    p.send(WM_KEYDOWN, VK_F5.0 as usize, 0);
    p.no_error()?;
    let copy = p.window.state.borrow().bind(EXE);
    let replacement = copy.version.ok_or("缺少替身文件身份")?;
    verify!(copy.source == *exe && copy.valid() && !identity.same_file(&replacement));
    verify!(p.selected().is_empty() && !p.frame(EXE).focused);
    println!("PASS stale EXE after button-down: refused, no receipt or inherited selection");
    verify!(fixture::witness::gate(exe).is_err() && fixture::witness::gate(link).is_err());
    verify!(fs::read(exe).map_err(io)? == fs::read(&original).map_err(io)?);
    println!("PASS witness lease: replaced link target rejected before any Shell launch");

    // The receipt seal and the launch gate both belong to the issued file.
    // Keep the rejected copy as evidence. Never re-arm it, even for equal bytes.
    fs::rename(exe, fixture.folder.join("replacement.bin")).map_err(io)?;
    fs::rename(&original, exe).map_err(io)?;
    p.send(WM_KEYDOWN, VK_F5.0 as usize, 0);
    p.no_error()?;
    let restored = p.window.state.borrow().bind(EXE);
    verify!(restored.source == *exe && restored.version == Some(identity) && restored.valid());
    verify!(!copy.valid() && p.selected().is_empty() && !p.frame(EXE).focused);
    let _locks = fixture::witness::gate(link)?;
    verify!(
        fs::read(exe).map_err(io)? == fs::read(std::env::current_exe().map_err(io)?).map_err(io)?
            && !fixture.report.try_exists().map_err(io)?
    );
    println!("PASS restored EXE: original identity and bytes, stale copy invalid, no re-arm");
    Ok(())
}

pub fn run() -> AppResult<()> {
    let fixture = Fixture::new()?;
    let p = fixture.probe()?;
    for id in [FILE, FOLDER, EXE, LINK, COMPUTER, BIN] {
        let selected = std::slice::from_ref(&fixture.items[id].source);
        let context = shell::context(selected, None, p.window.hwnd)?;
        let root = unsafe { CreatePopupMenu() }.map_err(error)?;
        let hr =
            unsafe { context.QueryContextMenu(root, 0, 1, 0x7fff, CMF_DEFAULTONLY | CMF_ITEMMENU) };
        let default = unsafe { GetMenuDefaultItem(root, 0, GMDI_USEDISABLED) };
        unsafe { DestroyMenu(root) }.map_err(error)?;
        hr.ok().map_err(error)?;
        println!(
            "Shell default: {} id={default} range={}",
            fixture.items[id].name,
            hr.0 & 65535
        );
        verify!((1..=0x7fff).contains(&default));
    }
    replace_and_restore(&fixture, &p)?;
    let cwd = std::env::current_dir().map_err(io)?;
    p.double_click(EXE);
    p.no_error()?;
    fixture.verify_report("double-click", &[], Some(&cwd))?;
    verify!(p.selected() == [EXE] && p.frame(EXE).focused);
    p.click(LINK, 0);
    verify!(
        p.selected() == [LINK] && p.frame(LINK).focused && unsafe { GetFocus() } == p.window.hwnd
    );
    p.send(WM_KEYDOWN, VK_RETURN.0 as usize, 0);
    p.no_error()?;
    fixture.verify("enter-link", true, &[])?;
    verify!(p.selected() == [LINK] && p.frame(LINK).focused);
    p.window.state.borrow_mut().single_click = true;
    p.click(EXE, 8);
    p.no_error()?;
    verify!(
        p.selected() == [EXE, LINK]
            && p.frame(EXE).focused
            && !fixture.report.try_exists().map_err(io)?
    );
    p.click(LINK, 0);
    p.no_error()?;
    fixture.verify("single-link", true, &[])?;
    verify!(p.selected() == [LINK] && p.frame(LINK).focused);
    println!("PASS activation focus: EXE, link, Ctrl+EXE (selection only), link");
    p.window.state.borrow_mut().single_click = false;
    p.double_click(BROKEN);
    verify!(
        p.window.last_error.take().is_some_and(|e| matches!(
            e,
            HostError::UnavailableLink { code: Some(_), .. }
        ) && e.message().contains("快捷方式目标不可用"))
            && !fixture.report.try_exists().map_err(io)?
    );
    fs::remove_file(&fixture.items[OTHER].source).map_err(io)?;
    p.double_click(OTHER);
    verify!(
        p.window
            .last_error
            .take()
            .is_some_and(|e| matches!(e, HostError::StaleItem(_)) && e.message().contains("已改变"))
            && !fixture.report.try_exists().map_err(io)?
    );
    println!("PASS unavailable shortcut / removed file: recoverable error, no launch");
    p.click(FILE, 0);
    let original = p.frame(FILE).icon;
    let updated = fixture.dir.join("改名后.txt");
    fs::rename(&fixture.items[FILE].source, &updated).map_err(io)?;
    p.pump_until(|| {
        let s = p.window.state.borrow();
        s.items().len() == fixture.items.len() - 1 && s.items().iter().any(|i| i.source == updated)
    })?;
    let selected = p.selected();
    verify!(selected.len() == 1);
    let id = selected[0];
    verify!(p.window.state.borrow().items()[id].source == updated);
    verify!(p.frame(id).focused && p.frame(id).icon == original);
    let new = fixture.dir.join("新增.txt");
    fs::write(&new, b"new").map_err(io)?;
    p.pump_until(|| {
        p.window
            .state
            .borrow()
            .items()
            .iter()
            .any(|i| i.source == new)
    })?;
    verify!(p.selected() == [id] && p.frame(id).focused && p.frame(id).icon == original);
    verify!(p.window.state.borrow().items()[id].source == updated);
    verify!(!fixture.report.try_exists().map_err(io)?);
    println!("PASS snapshot: external create, remove, rename retained cell, selection and focus");
    p.window.check_error()
}

fn placeholder_layout() -> AppResult<()> {
    use crate::model::{Key, Mods};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    thread_local! {static CANCELLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };}
    unsafe extern "system" fn cancel(_: HWND, _: u32, _: usize, _: u32) {
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            if GetGUIThreadInfo(GetCurrentThreadId(), &mut gui).is_ok()
                && gui.flags.contains(GUI_INMENUMODE)
                && EndMenu().is_ok()
            {
                CANCELLED.set(true);
            }
        }
    }
    let (_guard, items) = fixture::Samples::create()?;
    let p = Probe {
        window: Window::new(items, false)?,
        dir: &fixture::target()?,
    };
    p.window.state.borrow_mut().single_click = false;
    unsafe {
        let _ = ShowWindow(p.window.hwnd, SW_SHOWNORMAL);
    }
    p.ready()?;
    let start = center(p.frame(MISSING).icon);
    let occupied = center(p.frame(0).icon);
    let outside = Point { x: -50, y: 50 };
    let blank = Point {
        x: p.window.state.borrow().canvas.bounds.right / 2,
        y: 70,
    };
    verify!(p.window.state.borrow().desktop.hit(blank).is_none());
    let cells = || {
        let mut cells = p
            .frames()
            .into_iter()
            .map(|f| (f.id, f.icon))
            .collect::<Vec<_>>();
        cells.sort_by_key(|(id, _)| *id);
        cells
    };
    let before = cells();
    for to in [occupied, outside] {
        p.mouse(WM_LBUTTONDOWN, start, 1);
        p.mouse(WM_LBUTTONUP, to, 0);
        verify!(cells() == before);
    }
    p.window
        .state
        .borrow_mut()
        .desktop
        .key(Key::All, Mods::default());
    p.mouse(WM_LBUTTONDOWN, occupied, 1);
    p.mouse(WM_LBUTTONUP, outside, 0);
    verify!(cells() == before && p.selected().len() == before.len());
    p.window
        .state
        .borrow_mut()
        .desktop
        .key(Key::Escape, Mods::default());
    p.mouse(WM_RBUTTONDOWN, start, 2);
    let timer = unsafe { SetTimer(Some(p.window.hwnd), 0x5252, 25, Some(cancel)) };
    verify!(timer != 0);
    p.mouse(WM_RBUTTONUP, blank, 0);
    unsafe { KillTimer(Some(p.window.hwnd), timer) }.map_err(error)?;
    verify!(CANCELLED.get() && cells() == before);
    p.mouse(WM_LBUTTONDOWN, start, 1);
    p.mouse(WM_LBUTTONUP, blank, 0);
    verify!(p.frame(MISSING).icon != before[MISSING].1);
    verify!(!Path::new(&p.window.state.borrow().items()[MISSING].source).exists());
    println!(
        "PASS layout-only sample: icon / outside / selection rejected, right popup cancelled; own blank moved only layout"
    );
    p.no_error()
}

pub fn menus() -> AppResult<()> {
    use menu::probe::{Action::*, exercise};
    placeholder_layout()?;
    let fixture = Fixture::new()?;
    let p = fixture.probe()?;
    let owner = p.window.hwnd;
    let root = &fixture.folder;
    let right = |point: Point, flags: usize| {
        p.mouse(WM_RBUTTONDOWN, point, flags | 2);
        p.mouse(WM_RBUTTONUP, point, flags);
        p.no_error()
    };
    let icon = |id| center(p.frame(id).icon);
    unsafe {
        let _ = ShowWindow(owner, SW_SHOWNORMAL);
    }
    p.ready()?;
    p.capture("menu-owner.png")?;
    let bounds = p.window.state.borrow().canvas.bounds;
    let blank = Point {
        x: bounds.right / 2,
        y: 60,
    };
    verify!(p.window.state.borrow().desktop.hit(blank).is_none());
    exercise(owner, root, "background", Expand, || right(blank, 0))?;
    verify!(p.selected().is_empty());
    exercise(owner, root, "file", Cancel, || right(icon(FILE), 0))?;
    verify!(p.selected() == [FILE]);
    p.click(OTHER, 8);
    exercise(owner, root, "multi", Cancel, || right(icon(FILE), 0))?;
    verify!(p.selected() == [FILE, OTHER] && p.frame(FILE).focused);
    exercise(owner, root, "extended-folder", Cancel, || {
        right(icon(FOLDER), 4)
    })?;
    verify!(p.selected() == [FOLDER]);
    exercise(owner, root, "computer", Cancel, || right(icon(COMPUTER), 0))?;
    exercise(owner, root, "bin", Cancel, || right(icon(BIN), 0))?;
    if let Some(other) = Layout::physical()?.monitors.get(1) {
        unsafe {
            SetWindowPos(
                owner,
                None,
                other.work.left + 64,
                other.work.top + 64,
                0,
                0,
                SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .map_err(error)?;
        }
        exercise(owner, root, "secondary", Cancel, || right(icon(FILE), 0))?;
        verify!(unsafe { GetFocus() } == owner && p.selected() == [FILE]);
    }
    p.click(LINK, 0);
    exercise(owner, root, "keyboard", Cancel, || {
        p.send(WM_KEYDOWN, VK_APPS.0 as usize, 0);
        p.no_error()
    })?;
    exercise(owner, root, "shift-f10", Open { shift: false }, || {
        // The thread-local key array is private to this test's input queue.
        let mut keys = [0u8; 256];
        unsafe {
            GetKeyboardState(&mut keys).map_err(error)?;
            let before = keys;
            keys[VK_SHIFT.0 as usize] |= 128;
            SetKeyboardState(&keys).map_err(error)?;
            p.send(WM_KEYDOWN, VK_F10.0 as usize, 0);
            SetKeyboardState(&before).map_err(error)?;
        }
        p.no_error()
    })?;
    fixture.verify("f10-release", true, &[])?;
    p.pump_until(|| !p.window.state.borrow().rescan_pending())?;
    verify!(unsafe { GetFocus() } == owner && p.selected() == [LINK] && p.frame(LINK).focused);
    exercise(owner, root, "shift-right", Open { shift: false }, || {
        right(icon(LINK), 4)
    })?;
    fixture.verify("right-release", true, &[])?;
    p.pump_until(|| !p.window.state.borrow().rescan_pending())?;
    exercise(
        owner,
        root,
        "shortcut-command",
        Open { shift: true },
        || right(icon(LINK), 0),
    )?;
    fixture.verify("context-open", true, &[])?;
    p.pump_until(|| !p.window.state.borrow().rescan_pending())?;
    verify!(p.selected() == [LINK] && p.frame(LINK).focused);
    let renamed = fixture.dir.join("菜单关闭后.lnk");
    fs::rename(&fixture.items[LINK].source, &renamed).map_err(io)?;
    p.pump_until(|| {
        p.window
            .state
            .borrow()
            .items()
            .iter()
            .any(|item| item.source == renamed)
    })?;
    let selected = p.selected();
    verify!(selected.len() == 1 && p.frame(selected[0]).focused);
    verify!(p.window.state.borrow().items()[selected[0]].source == renamed);
    println!("PASS menu close: selection, keyboard focus, rename notification");
    let link = selected[0];
    exercise(owner, root, "stale", Replace(renamed), || {
        let result = right(icon(link), 0);
        verify!(result.is_err_and(|e| e.contains("已改变")));
        Ok(())
    })?;
    verify!(!fixture.report.exists());
    println!("PASS stale shortcut during popup: refused, no receipt");
    crate::live::modal_host(|session, layer| {
        p.window.state.borrow_mut().session = Some(std::rc::Rc::downgrade(&session));
        exercise(owner, root, "lost-host", Hide(layer), || {
            let result = right(icon(FILE), 0);
            verify!(result.is_err_and(|e| e.contains("宿主")));
            Ok(())
        })?;
        verify!(!fixture.report.exists() && !p.window.controller.active());
        Ok(())
    })?;
    p.window.check_error()
}
