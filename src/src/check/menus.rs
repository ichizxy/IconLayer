//! Real HWND checks. Drive only the current STA's own previews and accept
//! only the one selected test command. Separate observation from file tests.
use super::{actions::*, *};
use crate::{
    fixture::{self, ShellSamples as Fixture},
    menu::{self, Mode, probe},
    snapshot::Bound,
};
use std::fs;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[cfg(test)]
mod composition;
pub(crate) mod process;

thread_local! {
    // Unlike isolated(), this is true only after our private thread has
    // successfully attached to a new, non-input desktop.
    static PRIVATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    #[cfg(test)]
    static KEYS: std::cell::RefCell<Option<Vec<VIRTUAL_KEY>>> = const { std::cell::RefCell::new(None) };
}

// Sent messages don't update the queue's key state, and a queue refresh
// can overwrite SetKeyboardState. Scope a complete snapshot to this STA.
#[cfg(test)]
pub(crate) fn with_keys<T>(down: &[VIRTUAL_KEY], dispatch: impl FnOnce() -> T) -> T {
    struct Restore(Option<Vec<VIRTUAL_KEY>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            KEYS.set(self.0.take());
        }
    }

    assert!(PRIVATE.get() && isolated());
    let _restore = Restore(KEYS.replace(Some(down.to_vec())));
    dispatch()
}

#[cfg(test)]
pub(crate) fn key_down(key: VIRTUAL_KEY) -> bool {
    KEYS.with_borrow(|keys| keys.as_ref().map(|keys| keys.contains(&key)))
        .unwrap_or_else(|| unsafe { GetKeyState(key.0 as i32) } < 0)
}

// Parallel libtest fixtures can exhaust Windows desktop heap. The launcher
// holds this process-local slot through worker exit and CloseDesktop.
#[cfg(test)]
fn test_desktop_slot(
    thread: &thread::Thread,
) -> AppResult<(&str, std::sync::MutexGuard<'static, ()>)> {
    use std::sync::{Mutex, PoisonError};
    static SLOT: Mutex<()> = Mutex::new(());
    // Only libtest's module-qualified cases may wait. Neither the private
    // STA nor a helper it joins may block on the original launcher.
    if PRIVATE.get() {
        return Err("私有桌面测试不能嵌套".into());
    }
    let case = thread
        .name()
        .filter(|s| {
            s.contains("::")
                && s.split("::").all(|part| {
                    !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '_')
                })
        })
        .ok_or("私有测试名称无效")?;
    Ok((case, SLOT.lock().unwrap_or_else(PoisonError::into_inner)))
}

/// A real window and input queue, but no competition with the user's apps.
/// Do not switch the interactive desktop or transfer any COM object across.
pub fn private(test: impl FnOnce() -> AppResult<()> + Send + 'static) -> AppResult<()> {
    use crate::shell::error;
    use windows::{
        Win32::System::{Com::CoCreateGuid, StationsAndDesktops::*},
        core::HSTRING,
    };
    #[cfg(test)]
    let (_, _slot) = test_desktop_slot(&thread::current())?;
    let integration = std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--check-menu-integration");
    let stage = move |name: &str| {
        if integration {
            println!(r#"{{"integration":"teardown","stage":"{name}"}}"#);
        }
    };
    let worker = thread::spawn(move || -> AppResult<_> {
        let name = HSTRING::from(format!(
            "IconLayer-Menu-{:?}",
            unsafe { CoCreateGuid() }.map_err(error)?
        ));
        let flags = DESKTOP_CREATEWINDOW.0
            | DESKTOP_CREATEMENU.0
            | DESKTOP_READOBJECTS.0
            | DESKTOP_WRITEOBJECTS.0
            | DESKTOP_ENUMERATE.0;
        let desktop =
            unsafe { CreateDesktopW(&name, None, None, DESKTOP_CONTROL_FLAGS(0), flags, None) }
                .map_err(error)?;
        // Return the handle to the launcher even if the test panics. Only
        // after this STA exits can the launcher close its desktop.
        #[cfg(test)]
        let test = move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(test))
                .unwrap_or_else(|_| Err("检查线程异常退出".into()))
        };
        let result = unsafe { SetThreadDesktop(desktop) }
            .map_err(error)
            .and_then(|()| private_sta(test, stage));
        Ok((desktop.0 as usize, result))
    });
    let (desktop, result) = worker.join().map_err(|_| "检查线程异常退出")??;
    stage("worker_joined");
    unsafe { CloseDesktop(HDESK(desktop as _)) }.map_err(error)?;
    stage("desktop_closed");
    result
}

fn private_sta(test: impl FnOnce() -> AppResult<()>, stage: impl Fn(&str)) -> AppResult<()> {
    // Disable IME only on this non-input test thread, before OLE creates
    // windows. Native EDIT can still start a process-lived CicLoaderWndClass
    // helper, so its tests use process::private_test instead of private.
    #[cfg(test)]
    unsafe {
        use windows::Win32::{
            System::Threading::GetCurrentThreadId, UI::Input::Ime::ImmDisableIME,
        };
        if !ImmDisableIME(GetCurrentThreadId()).as_bool() {
            return Err("无法在私有测试线程停用输入法".into());
        }
    }
    let apartment = crate::shell::Apartment::enter()?;
    crate::session::isolate();
    PRIVATE.set(true);
    println!(
        r#"{{"scope":"owned_non_input_desktop","window":"RustIconLayer.Preview","global_input":false}}"#
    );
    let result = crate::window::outcome(test());
    stage("test_returned");
    drop(apartment);
    stage("apartment_left");
    result
}

impl Probe<'_> {
    pub(super) fn show(&self) -> AppResult<bool> {
        use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
        let owner = self.window.hwnd;
        let local = || {
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(owner, Some(&mut pid)) == GetCurrentThreadId()
                    && pid == GetCurrentProcessId()
            }
        };
        let private = PRIVATE.get();
        let show = || -> AppResult<()> {
            if private {
                verify!(isolated() && local());
            }
            unsafe {
                let _ = ShowWindow(owner, SW_SHOWNORMAL);
                let _ = SetFocus(Some(owner));
            }
            self.no_error()?;
            verify!(unsafe { GetFocus() } == owner);
            Ok(())
        };
        show()?;
        // STARTUPINFO can override nCmdShow on the first call only.
        let retry = private && !unsafe { IsWindowVisible(owner) }.as_bool();
        if retry {
            show()?;
        }
        if private {
            verify!(local() && unsafe { IsWindowVisible(owner) }.as_bool());
        }
        Ok(retry)
    }
    pub(super) fn right(&self, id: Option<usize>, shift: bool) -> AppResult<()> {
        let flags = if shift { 4 } else { 0 };
        let p = if let Some(i) = id {
            center(self.frame(i).icon)
        } else {
            let s = self.window.state.borrow();
            let p = Point {
                x: s.canvas.bounds.right - 18,
                y: 40,
            };
            verify!(s.desktop.hit(p).is_none());
            p
        };
        self.mouse(WM_RBUTTONDOWN, p, flags | 2);
        self.mouse(WM_RBUTTONUP, p, flags);
        self.no_error()
    }
    fn choose(
        &self,
        name: &str,
        id: Option<usize>,
        command: Option<&'static str>,
        rename: Option<&str>,
    ) -> AppResult<()> {
        probe::drive(self.dir, name, command, rename, || self.right(id, false))?;
        verify!(
            self.dir.join(format!("{name}.png")).is_file()
                && unsafe { GetFocus() } == self.window.hwnd
                && unsafe { GetCapture() }.is_invalid()
        );
        Ok(())
    }
    fn contexts(&self, mode: Mode, prefix: &str) -> AppResult<()> {
        let window = self.window.hwnd;
        let check = |tag: &str, ids: &[usize], key: Option<VIRTUAL_KEY>, shift: bool| {
            let name = format!("{prefix}-{tag}");
            let expected: Vec<_> = ids
                .iter()
                .map(|&i| self.window.state.borrow().items()[i].source.clone())
                .collect();
            let trigger = || {
                if let Some(key) = key {
                    let mut keys = [0u8; 256];
                    unsafe {
                        GetKeyboardState(&mut keys).map_err(crate::shell::error)?;
                        let before = keys;
                        keys[VK_SHIFT.0 as usize] = if shift { 128 } else { 0 };
                        SetKeyboardState(&keys).map_err(crate::shell::error)?;
                        self.send(WM_KEYDOWN, key.0 as usize, 0);
                        SetKeyboardState(&before).map_err(crate::shell::error)?;
                    }
                    self.no_error()
                } else {
                    self.right(ids.first().copied(), shift)
                }
            };
            probe::cancelled(mode, &expected, shift, || {
                if menu::presenter::Style::for_mode(mode).is_none() {
                    probe::exercise(window, self.dir, &name, probe::Action::Cancel, trigger)
                } else {
                    probe::drive(self.dir, &name, None, None, trigger)
                }
            })?;
            verify!(
                self.dir.join(format!("{name}.png")).is_file()
                    && self.selected() == ids
                    && unsafe { GetFocus() } == window
                    && unsafe { GetCapture() }.is_invalid()
            );
            Ok(())
        };
        self.send(WM_KEYDOWN, VK_ESCAPE.0 as usize, 0);
        check("background", &[], None, false)?;
        for (kind, id) in [
            ("file", FILE),
            ("link", LINK),
            ("computer", COMPUTER),
            ("bin", BIN),
            ("folder", FOLDER),
        ] {
            check(kind, &[id], None, false)?;
        }
        check("shift-folder", &[FOLDER], None, true)?;
        self.click(FILE, 0);
        self.click(OTHER, 8);
        check("multi", &[FILE, OTHER], None, false)?;
        self.click(LINK, 0);
        check("key", &[LINK], Some(VK_APPS), false)?;
        check("f10", &[LINK], Some(VK_F10), true)?;
        println!(
            "PASS {prefix}: 10 completed sessions; exact request, provider, targets, extended flags, HWND, image, selection, focus, capture, zero commands"
        );
        Ok(())
    }
    fn focus_safe(&self) -> AppResult<()> {
        // No scheduled operation: mimic stray input during a notification wait.
        let before = self.selected();
        let p = center(self.frame(FILE).icon);
        let l = LPARAM(((p.x as u16 as u32) | ((p.y as u16 as u32) << 16)) as isize);
        unsafe {
            SendMessageW(self.window.hwnd, WM_SETTINGCHANGE, None, None);
            for msg in [
                WM_LBUTTONDOWN,
                WM_LBUTTONUP,
                WM_LBUTTONDBLCLK,
                WM_LBUTTONUP,
                WM_RBUTTONDOWN,
                WM_RBUTTONUP,
                WM_CONTEXTMENU,
            ] {
                SendMessageW(self.window.hwnd, msg, None, Some(l));
            }
            SendMessageW(
                self.window.hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_RETURN.0 as usize)),
                None,
            );
        }
        verify!(before == self.selected() && !self.window.state.borrow().single_click);
        println!(
            "PASS isolated input lease: settings, stray Enter, double click, right click and context ignored"
        );
        self.no_error()
    }
}

pub fn observe() -> AppResult<()> {
    // Only an empty new directory, no sample files, no screenshots, no
    // shortcut, no command. The generated placeholder is never materialised.
    let dir = fixture::fresh_dir("menu-observe")?;
    let placeholder = Item {
        name: fixture::MISSING_NAME.into(),
        source: dir.join(fixture::MISSING_NAME).into(),
    };
    let p = Probe {
        window: Window::new(vec![placeholder], false)?,
        dir: &dir,
    };
    p.show()?;
    probe::exercise(
        p.window.hwnd,
        &dir,
        "observe",
        probe::Action::Observe,
        || p.right(None, false),
    )?;
    verify!(fs::read_dir(&dir).map_err(io)?.next().is_none());
    println!(
        r#"{{"probe":"--probe-menu","status":"pass","commands":0,"selection":"none","source":"isolated_folder"}}"#
    );
    Ok(())
}

pub fn modes() -> AppResult<()> {
    let f = Fixture::new()?;
    let p = f.probe()?;
    let retry = p.show()?;
    println!(r#"{{"preview_visible":true,"startup_show_retry":{retry}}}"#);
    p.ready()?;
    p.focus_safe()?;
    let owner = p.window.hwnd;
    verify!(p.window.theme() == Mode::Native);
    probe::untouched(owner, p.dir)?;
    probe::exercise(owner, p.dir, "native", probe::Action::Expand, || {
        p.right(None, false)
    })?;
    probe::exercise(
        owner,
        p.dir,
        "file-dynamic",
        probe::Action::ExpandFile,
        || p.right(Some(FILE), false),
    )?;
    p.contexts(Mode::Native, "native")?;
    probe::exercise(
        owner,
        p.dir,
        "native-management",
        probe::Action::ObserveManagement,
        || p.right(None, false),
    )?;
    verify!(p.window.theme() == Mode::Native);
    for mode in Mode::ALL.into_iter().filter(|mode| *mode != Mode::Native) {
        let name = mode.name();
        p.window.start_theme(mode);
        verify!(p.window.state.borrow().desktop.board.design() == mode.design());
        p.contexts(mode, name)?;
        if menu::presenter::Style::for_mode(mode).is_none() {
            continue;
        }
        probe::exercise(
            owner,
            p.dir,
            &format!("{name}-fallback"),
            probe::Action::Cancel,
            || p.choose(&format!("{name}-system"), Some(LINK), Some("system"), None),
        )?;
        verify!(p.window.theme() == mode);
    }
    p.window.start_theme(Mode::Native);
    verify!(p.window.state.borrow().desktop.board.design() == Mode::Native.design());
    probe::exercise(
        owner,
        p.dir,
        "switched-native",
        probe::Action::Cancel,
        || p.right(Some(LINK), false),
    )?;
    verify!(!f.report.exists());
    Ok(())
}

pub fn interactions() -> AppResult<()> {
    let f = Fixture::new()?;
    let p = f.probe()?;
    p.show()?;
    p.ready()?;
    menu::presenter::check(p.window.hwnd, p.dir)?;
    p.window.start_theme(Mode::Custom);
    for i in 0..8 {
        p.choose(&format!("repeat-{i}"), None, None, None)?;
    }
    // An object that disappeared before its menu opened must not be
    // rebound by title, even if it was replaced by a byte-identical file.
    let old = f.folder.join("old.lnk");
    fs::rename(&f.items[LINK].source, &old).map_err(io)?;
    fs::copy(&old, &f.items[LINK].source).map_err(io)?;
    verify!(
        p.choose("replaced", Some(LINK), Some("open"), None)
            .is_err_and(|e| e.contains("已改变"))
            && !f.report.exists()
    );
    println!("PASS replaced link: opening refused without callback");
    let stale = f.dir.join("stale-root");
    fs::create_dir(&stale).map_err(io)?;
    let root = Bound::directory(&stale)?;
    fs::rename(&stale, f.dir.join("prior-root")).map_err(io)?;
    fs::create_dir(&stale).map_err(io)?;
    verify!(menu::create::in_directory(menu::create::Kind::Folder, &root).is_err());
    verify!(fs::read_dir(stale).map_err(io)?.next().is_none());
    println!("PASS replaced root: no write");
    Ok(())
}

pub fn actions() -> AppResult<()> {
    let f = Fixture::new()?;
    let p = f.probe()?;
    p.show()?;
    p.ready()?;
    for (mode, name) in [(Mode::Builtin, "builtin"), (Mode::Custom, "custom")] {
        p.window.start_theme(mode);
        let label = format!("{name}-open");
        p.choose(&label, Some(LINK), Some("open"), None)?;
        f.verify(&label, true, &[])?;
        p.pump_until(|| !p.window.state.borrow().rescan_pending())?;
    }
    p.click(FILE, 0);
    p.click(OTHER, 8);
    for key in [VK_RETURN, VK_ESCAPE, VK_SPACE, VK_APPS] {
        p.send(WM_KEYDOWN, key.0 as usize, 1 << 30);
    }
    p.no_error()?;
    verify!(p.selected() == [FILE, OTHER] && !f.report.exists());
    println!("PASS stale key repeats after menu exit: selection intact, no receipt");
    let positions = || {
        (0..f.items.len())
            .map(|i| p.frame(i).icon)
            .collect::<Vec<_>>()
    };
    let first = positions();
    p.choose("sort-name", None, Some("name"), None)?;
    let names = positions();
    verify!(names != first && p.selected() == [FILE, OTHER]);
    p.choose("sort-type", None, Some("type"), None)?;
    verify!(names != positions() && p.selected() == [FILE, OTHER]);
    println!("PASS name/type: changed real model, same selected IDs");
    let added = f.dir.join("刷新.txt");
    fs::write(&added, b"new").map_err(io)?;
    p.choose("refresh", None, Some("refresh"), None)?;
    verify!(
        p.window
            .state
            .borrow()
            .items()
            .iter()
            .any(|i| i.source == added)
    );
    println!("PASS refresh: synchronous F5 snapshot visible before notification pump");
    use menu::create::{Kind, TEXT_FORMATS};
    let mut kinds = vec![Kind::Folder];
    kinds.extend(TEXT_FORMATS.iter().map(|format| format.kind));
    kinds.extend(menu::create::office().map(|(k, _)| k));
    kinds.push(Kind::Text("txt"));
    for (idx, kind) in kinds.into_iter().enumerate() {
        let tag = kind.name();
        let before = fs::read_dir(&f.dir).map_err(io)?.count();
        let rename = match tag {
            "folder" => Some("测试新目录"),
            "md" => Some("已改名.md"),
            _ => None,
        };
        let label = format!("new-{idx}-{tag}");
        p.choose(&label, None, Some(tag), rename)?;
        let selected = p.selected();
        verify!(selected.len() == 1 && p.frame(selected[0]).focused);
        let item = p.window.state.borrow().items()[selected[0]].clone();
        let path = Path::new(&item.source);
        verify!(
            path.parent() == Some(&f.dir)
                && fs::read_dir(&f.dir).map_err(io)?.count() == before + 1
        );
        if let Some(rename) = rename {
            verify!(item.name == rename);
        }
        match kind {
            Kind::Folder => verify!(path.is_dir()),
            Kind::Text(ext) => {
                verify!(
                    path.extension().is_some_and(|s| s == ext)
                        && fs::read(path).map_err(io)? == kind.initial()
                );
                if ext == "txt" && idx > 1 {
                    verify!(item.name.contains("(2)"));
                }
            }
            Kind::Office(ext) => {
                verify!(
                    path.extension().is_some_and(|s| s == ext)
                        && menu::create::matches_template(ext, path)?
                );
            }
        }
        println!(
            "PASS create {tag}: {}, selected, focus, exactly +1",
            item.name
        );
        if let Some((down, l)) = probe::outside(tag) {
            let mut actual = MSG::default();
            for (msg, w) in [(down, 1), (WM_LBUTTONUP, 0)] {
                verify!(
                    unsafe {
                        PeekMessageW(
                            &mut actual,
                            Some(p.window.hwnd),
                            WM_MOUSEFIRST,
                            WM_MOUSELAST,
                            PM_REMOVE,
                        )
                    }
                    .as_bool()
                        && actual.message == msg
                        && actual.wParam.0 == w
                        && actual.lParam == l
                );
                p.send(msg, w, l.0);
            }
            p.no_error()?;
            verify!(unsafe { GetCapture() }.is_invalid());
            println!("PASS rename outside-click: {down:#x} before UP, no stranded capture");
        }
    }
    println!(
        "PASS stale Enter before each rename: explicit confirmation or cancellation still required"
    );
    verify!(!f.report.exists());
    placeholder_alias(p.dir)
}

fn placeholder_alias(evidence: &Path) -> AppResult<()> {
    let (_samples, items) = fixture::Samples::create()?;
    let dir = Path::new(&items[0].source)
        .parent()
        .ok_or("缺少预览根目录")?;
    let root = Bound::directory(dir)?;
    let _lease = root.lock_directory()?;
    let dest = Bound::directory(Path::new(&items[0].source))?;
    let _folder = dest.lock_directory()?;
    println!("Default preview fixture: {}", fixture::evidence(dir));
    let p = Probe {
        window: Window::new(items, false)?,
        dir: evidence,
    };
    p.window.start_theme(Mode::Custom);
    p.window.state.borrow_mut().single_click = false;
    p.show()?;
    p.ready()?;
    verify!(p.window.state.borrow().placeholder(MISSING));
    for (label, name) in [
        ("case-alias", "样本.DAT"),
        ("exact-alias", fixture::MISSING_NAME),
    ] {
        p.choose(label, None, Some("json"), Some(name))?;
        let ids = p.selected();
        let [id] = ids.as_slice() else {
            return Err("样本选择不唯一".into());
        };
        let file = Path::new(&root.source).join(name);
        let item = Bound::capture(&file)?;
        {
            let s = p.window.state.borrow();
            verify!(!s.placeholder(*id) && s.items()[*id].source == file);
            verify!(
                s.items()
                    .iter()
                    .filter(|i| i.source.eq_ignore_ascii_case(file.as_os_str()))
                    .count()
                    == 1
            );
        }
        let bytes = fs::read(&file).map_err(io)?;
        verify!(bytes == menu::create::Kind::Text("json").initial());
        if name != fixture::MISSING_NAME {
            menu::create::rename(&root, &item, "先前样本.dat")?;
            p.send(WM_KEYDOWN, VK_F5.0 as usize, 0);
            p.no_error()?;
        } else {
            let folder = p
                .window
                .state
                .borrow()
                .items()
                .iter()
                .position(|i| i.source == dest.source)
                .ok_or("缺少样本目标")?;
            p.deliver(&[*id], folder, true, false)?;
            verify!(fs::read(Path::new(&dest.source).join(name)).map_err(io)? == bytes);
        }
        println!("PASS {label}: one real ID, selected, not a placeholder");
    }
    p.no_error()
}

#[cfg(test)]
mod desktop_admission {
    use super::*;

    #[test]
    fn nested_sta_and_joined_helper_cannot_wait_on_launcher() -> AppResult<()> {
        private(|| {
            verify!(private(|| Ok(())).is_err());
            verify!(process::private_test(|| Ok(())).is_err());
            // Bound the regression probe, not normal desktop admission.
            let (tx, rx) = std::sync::mpsc::channel();
            let helper = thread::spawn(move || tx.send(private(|| Ok(()))));
            verify!(matches!(
                rx.recv_timeout(Duration::from_secs(5)),
                Ok(Err(_))
            ));
            helper.join().unwrap().unwrap();
            Ok(())
        })
    }

    #[test]
    fn child_cannot_reuse_its_completion_event() -> AppResult<()> {
        process::private_test(|| {
            verify!(process::private_test(|| Ok(())).is_err());
            verify!(private(|| Ok(())).is_err());
            Ok(())
        })
    }

    #[test]
    fn failures_release_the_desktop_slot() -> AppResult<()> {
        assert_eq!(private(|| Err("fixture".into())), Err("fixture".into()));
        assert_eq!(
            private(|| panic!("fixture")),
            Err("检查线程异常退出".into())
        );
        private(|| Ok(()))
    }
}
