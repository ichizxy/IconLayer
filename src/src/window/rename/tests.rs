use super::*;
use crate::{
    check, fixture,
    model::{NativeLayout, Rect},
    operations::Command,
};
use std::{fs, path::PathBuf};
use windows::Win32::UI::Controls::{EM_GETFIRSTVISIBLELINE, EM_GETSEL};

#[test]
fn selection_and_hidden_suffix_are_derived_from_the_leaf() {
    for (leaf, display, dir, shown, selected, hidden) in [
        ("a.b.txt", "a.b.txt", false, "a.b.txt", "a.b", ""),
        ("a.b.txt", "a.b", false, "a.b", "a.b", ".txt"),
        ("中文📁.LnK", "别名", false, "中文📁", "中文📁", ".LnK"),
        (
            "带点.文件夹",
            "带点",
            true,
            "带点.文件夹",
            "带点.文件夹",
            "",
        ),
        (
            ".gitignore",
            ".gitignore",
            false,
            ".gitignore",
            ".gitignore",
            "",
        ),
        ("a.xyz", "别名", false, "a.xyz", "a", ""),
    ] {
        let name = Name::new(leaf, display, dir);
        assert_eq!((name.visible, name.hidden), (shown, hidden));
        assert_eq!(name.selection, selected.encode_utf16().count());
    }
}

#[test]
fn only_changed_or_removed_extensions_need_confirmation() {
    assert!(extension_changed("abc.txt", "abc.md"));
    assert!(extension_changed("abc.txt", "abc"));
    assert!(!extension_changed("abc", "abc.txt"));
    assert!(!extension_changed("abc.txt", "abc.TXT"));
    assert!(!extension_changed("abc.txt", "abc.md.txt"));
    assert!(!extension_changed("a.b.Ü", "a.c.ü"));
}

#[test]
fn screen_edges_and_above_icon_expansion() {
    for above in [false, true] {
        let placement = Placement {
            anchor: POINT { x: -20, y: 760 },
            work: RECT {
                left: -1200,
                top: 10,
                right: 0,
                bottom: 800,
            },
            width: 110,
            line: 24,
            above,
        };
        let tall = placement.rect(124, 100);
        assert_eq!(
            (tall.left, tall.top, tall.right, tall.bottom),
            (-124, 10, 0, 800)
        );
        assert_eq!(placement.rect(124, 3).bottom, if above { 762 } else { 800 });
    }
}

struct Input {
    initial: &'static str,
    selected: usize,
    typed: &'static str,
    key: Option<VIRTUAL_KEY>,
}

thread_local! {
    static INPUT: Cell<Option<Input>> = const { Cell::new(None) };
    static CAPTURE: Cell<Option<PathBuf>> = const { Cell::new(None) };
    static REPLACE_ALL: Cell<bool> = const { Cell::new(false) };
    static LOSE_FOCUS: Cell<bool> = const { Cell::new(false) };
    static PROMPT: Cell<Option<Answer>> = const { Cell::new(None) };
    static PROMPT_RESULT: RefCell<Option<AppResult<()>>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug)]
enum Answer {
    Accept,
    Reject,
    Close,
    Invalidate,
}

pub(super) struct PromptDriver(HWND, usize);

impl PromptDriver {
    pub(super) fn start(owner: HWND) -> AppResult<Self> {
        if !check::isolated() || PROMPT.get().is_none() {
            return Err("unexpected extension prompt".into());
        }
        let timer = unsafe { SetTimer(Some(owner), 0x72, 15, Some(answer_prompt)) };
        if timer == 0 {
            return Err("cannot drive private warning".into());
        }
        Ok(Self(owner, timer))
    }
}

impl Drop for PromptDriver {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.0), self.1);
        }
    }
}

unsafe extern "system" fn answer_prompt(owner: HWND, _: u32, _: usize, _: u32) {
    unsafe {
        let dialog = GetActiveWindow();
        if GetWindow(dialog, GW_OWNER).ok() != Some(owner) || !IsWindowVisible(dialog).as_bool() {
            return;
        }
        let Some(action) = PROMPT.take() else { return };
        let inspect = || -> AppResult<()> {
            if GetDlgItem(Some(dialog), IDCANCEL.0).map_err(error)? != GetFocus() {
                return Err("extension prompt must default to Cancel".into());
            }
            if let Some(path) = CAPTURE.take() {
                let mut r = RECT::default();
                GetWindowRect(dialog, &mut r).map_err(error)?;
                let mut dib = Dib::new(r.right - r.left, r.bottom - r.top)?;
                SendMessageW(
                    dialog,
                    WM_PRINT,
                    Some(WPARAM(dib.dc.0 as usize)),
                    Some(LPARAM(
                        (PRF_CLIENT | PRF_CHILDREN | PRF_NONCLIENT | PRF_ERASEBKGND) as _,
                    )),
                );
                dib.image().save(&path)?;
                println!("Native warning: {}", path.display());
            }
            Ok(())
        };
        let result = inspect();
        let close = result.is_err() || matches!(action, Answer::Close);
        PROMPT_RESULT.set(Some(result));
        if matches!(action, Answer::Invalidate) {
            SendMessageW(owner, WM_SHOWWINDOW, None, None);
        }
        if close {
            let _ = PostMessageW(Some(dialog), WM_CLOSE, WPARAM(0), LPARAM(0));
        } else {
            let button = if matches!(action, Answer::Reject) {
                IDCANCEL
            } else {
                IDOK
            };
            if let Ok(control) = GetDlgItem(Some(dialog), button.0) {
                SendMessageW(control, BM_CLICK, None, None);
            } else {
                let _ = PostMessageW(Some(dialog), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub(super) fn drive(owner: HWND, hwnd: HWND) -> AppResult<bool> {
    let Some(plan) = INPUT.take() else {
        return Ok(false);
    };
    unsafe {
        let selection = SendMessageW(hwnd, EM_GETSEL, None, None).0 as usize;
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut buf);
        let text = String::from_utf16_lossy(&buf[..n as usize]);
        if GetFocus() != hwnd
            || !GetCapture().is_invalid()
            || text != plan.initial
            || selection != plan.selected << 16
        {
            return Err(format!(
                "wrong focus, capture or name: {text:?}, selection {selection:x}"
            ));
        }
        if REPLACE_ALL.take() {
            SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
        if LOSE_FOCUS.take() {
            SetWindowTextW(hwnd, &HSTRING::from(plan.typed)).map_err(error)?;
            SetFocus(Some(owner)).map_err(error)?;
            return Ok(true);
        }
        let post = |msg, w, l| PostMessageW(Some(hwnd), msg, WPARAM(w), LPARAM(l)).map_err(error);
        post(WM_KEYDOWN, VK_RETURN.0 as usize, TEST_KEY | REPEAT)?;
        // Both keys belong to the IME while it owns a composition.
        post(WM_IME_STARTCOMPOSITION, 0, 0)?;
        post(WM_KEYDOWN, VK_RETURN.0 as usize, TEST_KEY)?;
        post(WM_KEYDOWN, VK_ESCAPE.0 as usize, TEST_KEY)?;
        post(WM_IME_ENDCOMPOSITION, 0, 0)?;
        for unit in plan.typed.encode_utf16() {
            post(WM_CHAR, unit as usize, check::input::TEST_CHAR)?;
        }
        if let Some(key) = plan.key {
            post(WM_KEYDOWN, key.0 as usize, TEST_KEY)?;
        } else {
            for (msg, w) in [(WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
                PostMessageW(Some(owner), msg, WPARAM(w), LPARAM(0)).map_err(error)?;
            }
        }
    }
    Ok(true)
}

// Print only the two owned HWNDs, so the image includes the real EDIT's
// default background, border and selection without reading desktop pixels.
pub(super) fn before_close(surface: &Surface, hwnd: HWND) -> AppResult<()> {
    let Some(path) = CAPTURE.take() else {
        return Ok(());
    };
    let mut rect = RECT::default();
    let mut format = RECT::default();
    let mut origin = POINT::default();
    let (frame, canvas) = {
        let s = surface.state.borrow();
        (
            s.desktop
                .icon_frame(s.canvas.editing.ok_or("missing editor")?),
            s.canvas.bounds,
        )
    };
    unsafe {
        GetWindowRect(hwnd, &mut rect).map_err(error)?;
        ClientToScreen(surface.hwnd, &mut origin)
            .ok()
            .map_err(error)?;
        SendMessageW(hwnd, EM_GETRECT, None, Some(LPARAM((&raw mut format) as _)));
        let lines = SendMessageW(hwnd, EM_GETLINECOUNT, None, None).0 as i32;
        let first = SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, None, None).0;
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        let left = rect.left - origin.x;
        let top = rect.top - origin.y;
        let mid = (frame.label.left + frame.label.right) / 2 - canvas.left;
        let dy = top - frame.label.top + canvas.top;
        println!(
            "EDIT {}: {}x{} lines={lines}, first={first}, format={format:?}, dx={} dy={dy} line_px={}",
            path.display(),
            w,
            h,
            left + w / 2 - mid,
            frame.line_px
        );
        let scene = Dib::new(canvas.right - canvas.left, canvas.bottom - canvas.top)?;
        surface.paint(Some(scene.dc))?;
        let edit = Dib::new(w, h)?;
        SendMessageW(
            hwnd,
            WM_PRINT,
            Some(WPARAM(edit.dc.0 as usize)),
            Some(LPARAM((PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as _)),
        );
        BitBlt(scene.dc, left, top, w, h, Some(edit.dc), 0, 0, SRCCOPY).map_err(error)?;
        let mut crop = Dib::new(336, 245)?;
        BitBlt(
            crop.dc,
            0,
            0,
            crop.w,
            crop.h,
            Some(scene.dc),
            mid - crop.w / 2,
            frame.icon.top - canvas.top - 32,
            SRCCOPY,
        )
        .map_err(error)?;
        crop.image().save(&path)?;
        if let Some(family) = &surface.state.borrow().desktop.label_font().family {
            let font = HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as _);
            let mut face = LOGFONTW::default();
            let size = size_of::<LOGFONTW>() as i32;
            if GetObjectW(font.into(), size, Some((&raw mut face).cast())) != size {
                return Err("无法读取重命名字体".into());
            }
            let actual = String::from_utf16_lossy(&face.lfFaceName);
            let actual = actual.trim_end_matches('\0');
            println!("EDIT font={actual}, height={}", face.lfHeight);
            if actual != family {
                return Err("重命名框未使用所选字体".into());
            }
        }
        if first != 0
            || h != lines * frame.line_px + 4
            || (left + w / 2 - mid).abs() > 1
            || dy != -1
            || format.bottom - format.top < frame.line_px * lines
        {
            return Err("editor clipped or detached from label".into());
        }
    }
    Ok(())
}

fn center(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn button(app: &Surface, msg: u32, w: usize, at: Point) {
    let l = (at.x as u16 as u32) | ((at.y as u16 as u32) << 16);
    check::send_owned(app.hwnd, msg, w, l as isize);
}

fn click(app: &Window, down: u32, at: Point) -> AppResult<()> {
    button(app, down, 1, at);
    button(app, WM_LBUTTONUP, 0, at);
    app.check_error()?;
    if let Some(e) = app.last_error.take() {
        return Err(e);
    }
    assert!(INPUT.take().is_none(), "editor not entered");
    assert!(app.state.borrow().canvas.editing.is_none());
    assert!(unsafe { GetCapture() }.is_invalid());
    Ok(())
}

fn preview(dir: &Path, files: &[(&str, &str)]) -> AppResult<Window> {
    let mut items = Vec::new();
    for &(leaf, display) in files {
        let path = dir.join(leaf);
        fs::write(&path, leaf).map_err(|e| e.to_string())?;
        items.push(Item {
            name: display.into(),
            source: path.into(),
        });
    }
    preview_items(items)
}

pub(in crate::window) fn preview_items(items: Vec<Item>) -> AppResult<Window> {
    // Restricted construction gives us stock images, no clipboard listener,
    // image provider, watcher, real desktop, or OLE drag/drop registration.
    let source = Source::new(&items, false)?;
    let mut app = Window::build(items, source, None, false, false, None, true)?;
    app.0.controls = Controls::Interactive;
    unsafe {
        let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
    }
    {
        let mut s = app.state.borrow_mut();
        let count = s.items.len();
        let sources = (0..count).map(|i| s.bind(i)).collect::<Vec<_>>();
        let rows = sources
            .iter()
            .enumerate()
            .map(|(i, b)| b.layout_item(&s.items[i].name, &s.parsing[i]))
            .collect();
        s.images.replace(sources, &vec![None; count]);
        let mut desktop = Desktop::listed_native(
            rows,
            NativeLayout {
                points: (0..count)
                    .map(|i| {
                        Some(Point {
                            x: 185 + i as i32 * 210,
                            y: 74,
                        })
                    })
                    .collect(),
                icon: 72,
                step: Point { x: 172, y: 166 },
                grid: true,
                auto: false,
            },
        )?;
        s.layout.monitors[0].dpi = 144;
        s.layout.reflow(&s.items, true, &mut desktop)?;
        s.desktop = desktop;
    }
    Ok(app)
}

pub(in crate::window) fn check_label_actions(
    app: &Window,
    old_label: Rect,
    path: PathBuf,
) -> AppResult<()> {
    let frame = app.state.borrow().desktop.icon_frame(0);
    let visible = app.state.borrow().desktop.labels_visible();
    let icon = center(frame.icon);
    click(app, WM_LBUTTONDOWN, icon)?;
    button(app, WM_LBUTTONDBLCLK, 1, icon);
    assert!(matches!(
        app.state.borrow().press.as_ref().unwrap().click,
        Some(Click::Open(_))
    ));
    app.cancel(); // Examine the intent; never dispatch a Shell open.
    let plan = |typed, key| {
        INPUT.set(Some(Input {
            initial: "Mira",
            selected: 4,
            typed,
            key: Some(key),
        }));
    };
    CAPTURE.set(Some(path));
    if visible {
        plan("", VK_ESCAPE);
        click(app, WM_LBUTTONDBLCLK, center(frame.label))?;
    } else {
        // Check the old title even with this item already selected.
        let blank = center(old_label);
        assert_eq!(app.state.borrow().desktop.hit(blank), None);
        for down in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK] {
            button(app, down, 1, blank);
            assert!(app.state.borrow().press.as_ref().unwrap().click.is_none());
            app.cancel();
        }
        click(app, WM_LBUTTONDOWN, icon)?;
        plan("", VK_ESCAPE);
        check::send_owned(app.hwnd, WM_KEYDOWN, VK_F2.0 as usize, 1);
        if let Some(e) = app.last_error.take() {
            return Err(e);
        }
        assert!(INPUT.take().is_none());
        let (dir, revision) = {
            let state = app.state.borrow();
            (state.root(), state.revision)
        };
        plan("Nova", VK_RETURN);
        app.execute(menu::Action::File(Command::Rename), &dir, revision)?;
        assert!(INPUT.take().is_none());
    }
    assert!(CAPTURE.take().is_none());
    assert!(app.state.borrow().canvas.editing.is_none());
    assert_eq!(unsafe { GetFocus() }, app.hwnd);
    app.check_error()
}

#[test]
fn label_edit_in_a_private_window() -> AppResult<()> {
    fixture::project_target()?;
    check::menus::process::private_test(|| {
        label_actions_do_not_steal_open_or_selection_gestures()?;
        select_type_and_commit()?;
        outside_click_keeps_hidden_extension_and_queue_order()?;
        confirm_extension_changes()
    })
}

fn confirm_extension_changes() -> AppResult<()> {
    let evidence = fixture::fresh_dir("inline-rename-warning")?;
    for (answer, new, key) in [
        (Answer::Reject, "abc.md", Some(VK_RETURN)),
        (Answer::Close, "abc", None),
        (Answer::Invalidate, "abc.md", Some(VK_RETURN)),
        (Answer::Accept, "abc.md", None),
    ] {
        let dir = fixture::fresh_dir("inline-rename-extension")?;
        let app = preview(&dir, &[("abc.txt", "abc.txt"), ("other.txt", "other.txt")])?;
        let label = center(app.state.borrow().desktop.icon_frame(0).label);
        click(&app, WM_LBUTTONDOWN, label)?;
        REPLACE_ALL.set(true);
        LOSE_FOCUS.set(matches!(answer, Answer::Close));
        INPUT.set(Some(Input {
            initial: "abc.txt",
            selected: 3,
            typed: new,
            key,
        }));
        click(&app, WM_LBUTTONDBLCLK, label)?;
        assert!(app.pending_rename.borrow().is_some() && dir.join("abc.txt").exists());
        if matches!(answer, Answer::Accept) {
            // Let the actual outside press finish before the idle warning;
            // changing selection must not retarget the pending rename.
            replay_outside(&app);
            let other = center(app.state.borrow().desktop.icon_frame(1).icon);
            click(&app, WM_LBUTTONDOWN, other)?;
            assert!(app.state.borrow().desktop.selection().eq([1]));
            CAPTURE.set(Some(evidence.join("prompt.png")));
        }
        PROMPT.set(Some(answer));
        check::send_owned(app.hwnd, WM_TIMER, 1, 0);
        app.check_error()?;
        PROMPT_RESULT.take().ok_or("warning not presented")??;
        let accepted = matches!(answer, Answer::Accept);
        assert_eq!(dir.join(new).exists(), accepted);
        assert_eq!(dir.join("abc.txt").exists(), !accepted);
        assert_eq!(fs::read(dir.join("other.txt")).unwrap(), b"other.txt");
        assert_eq!(
            fs::read(dir.join(if accepted { new } else { "abc.txt" })).unwrap(),
            b"abc.txt"
        );
        assert!(app.pending_rename.borrow().is_none());
        println!("PASS extension warning: {answer:?}; target={new}, committed={accepted}");
    }
    Ok(())
}

fn select_type_and_commit() -> AppResult<()> {
    let dir = fixture::fresh_dir("inline-rename-files")?;
    let evidence = fixture::fresh_dir("inline-rename-images")?;
    let app = preview(&dir, &[("abc.txt", "abc.txt")])?;
    let frame = || app.state.borrow().desktop.icon_frame(0);
    let start = dir.join("abc.txt");
    let stamp = snapshot::stamp(start.as_os_str()).ok_or("missing source")?;
    click(&app, WM_LBUTTONDOWN, center(frame().label))?;
    assert!(app.state.borrow().desktop.selection().eq([0]));
    let plan = |typed, key| {
        INPUT.set(Some(Input {
            initial: "abc.txt",
            selected: 3,
            typed,
            key,
        }))
    };
    plan("", Some(VK_ESCAPE));
    CAPTURE.set(Some(evidence.join("selected.png")));
    click(&app, WM_LBUTTONDBLCLK, center(frame().label))?;
    plan("较长的标题与数字12345 ", Some(VK_ESCAPE));
    CAPTURE.set(Some(evidence.join("wrapped.png")));
    check::send_owned(app.hwnd, WM_KEYDOWN, VK_F2.0 as usize, 1);
    if let Some(e) = app.last_error.take() {
        return Err(e);
    }
    assert!(INPUT.take().is_none());
    assert_eq!(fs::read(&start).unwrap(), b"abc.txt");
    assert_eq!(unsafe { GetFocus() }, app.hwnd);
    println!(
        "PASS fast second click, F2 -> wrapped edit, IME confirmation, Esc -> original path, bytes and focus"
    );
    plan("中文名称", Some(VK_RETURN));
    CAPTURE.set(Some(evidence.join("typed.png")));
    click(&app, WM_LBUTTONDOWN, center(frame().label))?;
    let renamed = dir.join("中文名称.txt");
    assert!(!start.exists());
    assert_eq!(fs::read(&renamed).unwrap(), b"abc.txt");
    assert!(snapshot::stamp(renamed.as_os_str()).is_some_and(|v| stamp.same_file(&v)));
    assert!(app.state.borrow().desktop.selection().eq([0]));
    assert_eq!(app.state.borrow().items[0].source, renamed);
    println!(
        "PASS slow second click + Enter: abc.txt -> 中文名称.txt; file identity and selection retained"
    );
    let (root, revision) = {
        let s = app.state.borrow();
        (s.root(), s.revision)
    };
    INPUT.set(Some(Input {
        initial: "中文名称.txt",
        selected: 4,
        typed: "取消",
        key: Some(VK_ESCAPE),
    }));
    app.execute(menu::Action::File(Command::Rename), &root, revision)?;
    assert!(INPUT.take().is_none() && renamed.exists());
    println!("PASS menu Rename command + Esc (no Shell popup)");
    let other = dir.join("见证.txt");
    fs::write(&other, b"keep").map_err(|e| e.to_string())?;
    INPUT.set(Some(Input {
        initial: "中文名称.txt",
        selected: 4,
        typed: "见证",
        key: Some(VK_RETURN),
    }));
    assert!(
        app.execute(menu::Action::File(Command::Rename), &root, revision)
            .is_err()
    );
    assert!(INPUT.take().is_none());
    assert_eq!(fs::read(&other).unwrap(), b"keep");
    assert_eq!(fs::read(&renamed).unwrap(), b"abc.txt");
    assert_eq!(unsafe { GetFocus() }, app.hwnd);
    INPUT.set(Some(Input {
        initial: "新建文件夹",
        selected: 5,
        typed: "取消",
        key: Some(VK_ESCAPE),
    }));
    app.execute(
        menu::Action::New(menu::create::Kind::Folder),
        &root,
        revision,
    )?;
    assert!(INPUT.take().is_none() && dir.join("新建文件夹").is_dir());
    println!("PASS conflict keeps both files; new folder + Esc keeps created folder");
    app.check_error()
}

fn replay_outside(app: &Window) {
    for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        let mut next = MSG::default();
        assert!(
            unsafe {
                PeekMessageW(
                    &mut next,
                    Some(app.hwnd),
                    WM_MOUSEFIRST,
                    WM_MOUSELAST,
                    PM_REMOVE,
                )
            }
            .as_bool()
        );
        assert_eq!(next.message, msg);
        check::send_owned(app.hwnd, msg, next.wParam.0, next.lParam.0);
    }
    assert!(unsafe { GetCapture() }.is_invalid());
}

fn outside_click_keeps_hidden_extension_and_queue_order() -> AppResult<()> {
    for (leaf, shown, renamed) in [
        ("草稿.txt", "草稿", "完成.txt"),
        ("草稿.LnK", "草稿", "完成.LnK"),
    ] {
        let dir = fixture::fresh_dir("inline-rename-hidden")?;
        let app = preview(&dir, &[(leaf, shown)])?;
        let label = center(app.state.borrow().desktop.icon_frame(0).label);
        click(&app, WM_LBUTTONDOWN, label)?;
        INPUT.set(Some(Input {
            initial: shown,
            selected: 2,
            typed: "完成",
            key: None,
        }));
        click(&app, WM_LBUTTONDOWN, label)?;
        assert_eq!(fs::read(dir.join(renamed)).unwrap(), leaf.as_bytes());
        assert!(!dir.join(leaf).exists());
        replay_outside(&app);
        println!("PASS outside click: {leaf} -> {renamed}; DOWN/UP still ordered");
    }
    Ok(())
}

fn label_actions_do_not_steal_open_or_selection_gestures() -> AppResult<()> {
    let dir = fixture::fresh_dir("inline-rename-gestures")?;
    let mut app = preview(&dir, &[("a.txt", "a.txt"), ("b.txt", "b.txt")])?;
    let frame = app.state.borrow().desktop.icon_frame(0);
    let label = center(frame.label);
    click(&app, WM_LBUTTONDOWN, label)?;
    let checkbox = center(app.state.borrow().desktop.icon_frame(0).checkbox.unwrap());
    let intent = |app: &Window, down, flags, at| {
        button(app, down, flags, at);
        let result = match &app.state.borrow().press.as_ref().unwrap().click {
            None => "select",
            Some(Click::Open(_)) => "open",
            Some(Click::Rename(_)) => "rename",
        };
        // Never dispatch an open or start OLE.
        app.cancel();
        result
    };
    assert_eq!(
        intent(&app, WM_LBUTTONDBLCLK, 1, center(frame.icon)),
        "open"
    );
    assert_eq!(intent(&app, WM_LBUTTONDOWN, 1, label), "rename");
    let stamp = app.state.borrow_mut().stamps[0].take();
    assert_eq!(intent(&app, WM_LBUTTONDOWN, 1, label), "select");
    assert_eq!(intent(&app, WM_LBUTTONDBLCLK, 1, label), "open");
    app.state.borrow_mut().stamps[0] = stamp;
    assert_eq!(intent(&app, WM_LBUTTONDOWN, 9, label), "select");
    assert_eq!(intent(&app, WM_LBUTTONDOWN, 5, label), "select");
    assert_eq!(intent(&app, WM_LBUTTONDOWN, 1, checkbox), "select");
    app.state
        .borrow_mut()
        .desktop
        .key(Key::All, Mods::default());
    assert_eq!(intent(&app, WM_LBUTTONDOWN, 1, label), "select");
    click(&app, WM_LBUTTONDOWN, label)?;
    app.state.borrow_mut().single_click = true;
    assert_eq!(intent(&app, WM_LBUTTONDOWN, 1, label), "open");
    app.state.borrow_mut().single_click = false;
    for controls in [Controls::Review, Controls::Samples] {
        app.0.controls = controls;
        assert_eq!(intent(&app, WM_LBUTTONDBLCLK, 1, label), "select");
    }
    app.0.controls = Controls::Interactive;
    // The pressure fixture uses the model's own drag preview and endpoint,
    // never OLE, global keyboard/mouse or a real desktop.
    app.state.borrow_mut().layered = true;
    button(&app, WM_LBUTTONDOWN, 1, label);
    assert!(matches!(
        app.state.borrow().press.as_ref().unwrap().click,
        Some(Click::Rename(_))
    ));
    button(
        &app,
        WM_LBUTTONUP,
        0,
        Point {
            x: label.x + 145,
            y: label.y + 100,
        },
    );
    assert!(app.last_error.borrow().is_none() && app.state.borrow().canvas.editing.is_none());
    assert!(unsafe { GetCapture() }.is_invalid());
    println!(
        "PASS image double-click and single-click policy retain open intent; modifiers, checkbox, group, read-only, drag do not rename"
    );
    app.check_error()
}
