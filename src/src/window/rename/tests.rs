use super::*;

impl Surface {
    pub(crate) fn preview_rules(&self, enabled: bool) -> AppResult<()> {
        use crate::settings::MenuScope::*;
        assert!(crate::session::isolated() && !self.files.live());
        let mut prefs = self.settings.current();
        prefs.menu_organization = enabled;
        for scope in [Desktop, File, Multiple, Folder] {
            let verb = if scope == Desktop { "paste" } else { "copy" };
            let key = desktop_settings::catalog::identity::standard(scope, verb, "").key;
            let roots = std::slice::from_ref(&key);
            let folder = prefs.create_folder(scope, roots, None, "文件验证")?;
            prefs.move_node(scope, roots, &key, Some(&folder), None)?;
        }
        self.settings.commit(prefs)
    }
}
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
        let name = edit_name(leaf, display, dir);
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
            align: if above {
                Align::AboveIcon
            } else {
                Align::BelowIcon
            },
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
    static ROW: Cell<Option<(Rect, i32)>> = const { Cell::new(None) };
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
        if !crate::session::isolated() || PROMPT.get().is_none() {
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

pub(in crate::window) fn check_row_edit(
    app: &Surface,
    root: &Path,
    label: Rect,
    em: i32,
) -> AppResult<()> {
    ROW.set(Some((label, em)));
    CAPTURE.set(Some(root.join("row-edit.png")));
    menu::probe::drive(root, "row", None, None, || {
        check::send_owned(app.hwnd, WM_KEYDOWN, VK_F2.0 as usize, 0);
        Ok(())
    })?;
    assert!(
        ROW.take().is_none() && CAPTURE.take().is_none(),
        "F2 did not open a row editor"
    );
    if let Some(e) = app.last_error.take() {
        return Err(e.into());
    }
    Ok(())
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
        use crate::render::Editing;
        let frame = match s.canvas.editing.ok_or("missing editor")? {
            Editing::Desktop(id) => s.desktop.icon_frame(id),
            Editing::Directory(tab, id) => s.canvas.directories[&tab].cells[&id].frame.clone(),
        };
        (frame, s.canvas.bounds)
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
        let above = frame.label.top < frame.icon.top;
        let dy = if above {
            top + h - frame.label.bottom + canvas.top
        } else {
            top - frame.label.top + canvas.top
        };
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
        let row = ROW.take();
        // A wide row's text starts next to its icon, not at the midpoint.
        let (x, width) = if row.is_some() {
            let x = (frame.icon.left - canvas.left - 12).max(0);
            (x, (left + w + 16 - x).min(scene.w - x))
        } else {
            ((mid - 168).clamp(0, (scene.w - 336).max(0)), 336)
        };
        let mut crop = Dib::new(width, 245)?;
        BitBlt(
            crop.dc,
            0,
            0,
            crop.w,
            crop.h,
            Some(scene.dc),
            x,
            ((frame.icon.top - canvas.top).min(top) - 32).clamp(0, (scene.h - crop.h).max(0)),
            SRCCOPY,
        )
        .map_err(error)?;
        crop.image().save(&path)?;
        if let Some((cell, em)) = row {
            let font = HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as _);
            let mut face = LOGFONTW::default();
            let size = size_of::<LOGFONTW>() as i32;
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            if GetObjectW(font.into(), size, Some((&raw mut face).cast())) != size
                || face.lfHeight != -em
                || style & (ES_CENTER | ES_MULTILINE | ES_AUTOHSCROLL) != ES_AUTOHSCROLL
                || lines != 1
                || left + canvas.left != cell.left
                || left + canvas.left + w > cell.right
                || w < (4 * em).min(cell.right - cell.left)
                || (top + canvas.top + h / 2 - cell.middle().y).abs() > 1
            {
                return Err(format!(
                    "row editor detached from {cell:?}: {left},{top} {w}x{h}, font={}",
                    face.lfHeight
                ));
            }
            if path.ends_with("row-long.png") {
                // EM_GETFIRSTVISIBLELINE counts lines on this EDIT. Verify
                // the last glyph is in the viewport, not just the row count.
                let last = GetWindowTextLengthW(hwnd) - 1;
                let at = SendMessageW(
                    hwnd,
                    windows::Win32::UI::Controls::EM_POSFROMCHAR,
                    Some(WPARAM(last as usize)),
                    None,
                );
                let x = at.0 as i16 as i32;
                if w != cell.right - cell.left || !(0..w).contains(&x) {
                    return Err(format!("suffix not visible: {x} in {w}"));
                }
            } else if w >= cell.right - cell.left {
                return Err("short name consumed the whole column".into());
            } else if path.ends_with("row-short.png") {
                let x = SendMessageW(hwnd, EM_POSFROMCHAR, None, None).0 as i16;
                let sel = SendMessageW(hwnd, EM_GETSEL, None, None).0;
                if x < 0 || sel != 2 | (2 << 16) {
                    return Err(format!("shortened name still scrolled: {x}, caret={sel:x}"));
                }
            }
            return Ok(());
        }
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
            || dy != if above { 2 } else { -1 }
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
        return Err(e.into());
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
        let count = s.items().len();
        let sources = s.listing().bindings(s.source());
        let rows = s.listing().rows(s.source(), false, true);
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
        s.layout.reflow(s.items(), true, &mut desktop)?;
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
        app.state.borrow().mouse().pending_click(),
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
            assert!(app.state.borrow().mouse().pending_click().is_none());
            app.cancel();
        }
        click(app, WM_LBUTTONDOWN, icon)?;
        plan("", VK_ESCAPE);
        check::send_owned(app.hwnd, WM_KEYDOWN, VK_F2.0 as usize, 1);
        if let Some(e) = app.last_error.take() {
            return Err(e.into());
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

fn install_native(
    app: &Window,
    monitors: Vec<crate::screens::Monitor>,
    seed: NativeLayout,
    points: Option<u8>,
    small: bool,
    visible: bool,
) -> AppResult<()> {
    let mut s = app.state.borrow_mut();
    let rows = s.listing().rows(s.source(), false, true);
    let mut d = Desktop::listed_native(rows, seed)?;
    let layout = Layout {
        bounds: s.layout.bounds,
        monitors,
    };
    layout.reflow(s.items(), true, &mut d)?;
    if small {
        d.set_icon_size(Some(crate::model::IconSize::Small))?;
    }
    layout.apply_labels(
        s.items(),
        &mut d,
        &crate::text::LabelFont {
            family: None,
            points,
        },
        visible,
    )?;
    s.desktop = d;
    Ok(())
}

#[test]
fn native_click_targets_in_a_private_window() -> AppResult<()> {
    use crate::{
        model::Layer,
        ole::{Hit, Host},
        screens::Monitor,
    };
    fixture::project_target()?;
    check::menus::process::private_test(|| {
        const A: &str = "年度项目技术资料归档修订说明及相关附件汇总清单最终确认版.pdf";
        const B: &str = "年终报告修订版";
        let dir = fixture::fresh_dir("native-click")?;
        let evidence = fixture::fresh_dir("native-click-images")?;
        let app = preview(&dir, &[(A, A), (B, B)])?;
        let p = |x, y| Point { x, y };
        let monitor = |left: i32, right, bottom, dpi| Monitor {
            id: left.to_string(),
            dpi,
            work: Rect {
                left,
                top: 0,
                right,
                bottom,
            },
        };
        let install = |monitors, seed, points, small, visible| {
            install_native(&app, monitors, seed, points, small, visible)
        };
        let grid = |a, b| NativeLayout {
            points: vec![Some(a), Some(b)],
            icon: 74,
            step: p(115, 150),
            grid: true,
            auto: false,
        };
        let frame = |i| app.state.borrow().desktop.icon_frame(i);
        let paint = || app.paint(None);

        for pt in [None, Some(24)] {
            install(
                vec![monitor(0, 230, 1360, 144)],
                grid(p(20, 7), p(20, 157)),
                pt,
                false,
                true,
            )?;
            let under = p(57, 194);
            let origin = p(57, 44);
            assert_eq!(app.provider_name(under), B);
            click(&app, WM_LBUTTONDOWN, origin)?;
            paint()?;
            assert_eq!(frame(0).layer, Layer::Unfolded);
            assert!(frame(0).label.contains(under));
            assert_eq!(app.provider_name(under), A);
            for (msg, flags) in [(WM_LBUTTONDOWN, 1), (WM_RBUTTONDOWN, 2)] {
                button(&app, WM_MOUSEMOVE, 0, under);
                button(&app, msg, flags, under);
                assert_eq!(app.state.borrow().desktop.pressed(), Some(0));
                if msg == WM_LBUTTONDOWN {
                    assert!(matches!(
                        app.state.borrow().mouse().pending_click(),
                        Some(Click::Rename(_))
                    ));
                }
                app.cancel(); // No Shell dispatch or popup.
            }
            button(&app, WM_LBUTTONDOWN, 1, origin);
            app.state.borrow_mut().desktop.move_to(under);
            assert!(app.state.borrow().desktop.dragging());
            assert_eq!(app.state.hit(under, true), Hit::Layout); // never Shell(B)
            app.cancel();
            println!("PASS {pt:?} (57,194) compact=B expanded=A: UIA, left, right, layout drag");
        }

        // An imported image can overlap a compact label. The image wins
        // even when the other item is the lone selection but focus moved.
        let mut free = grid(p(20, 7), p(20, 85));
        free.grid = false;
        install(vec![monitor(0, 230, 480, 144)], free, None, false, true)?;
        click(&app, WM_LBUTTONDOWN, p(57, 44))?;
        app.state.borrow_mut().desktop.focus_item(1);
        let overlap = p(57, 122);
        assert!(frame(0).label.contains(overlap) && frame(1).icon.contains(overlap));
        assert_eq!(app.provider_name(overlap), B);
        assert_eq!(app.state.borrow().desktop.hit(overlap), Some(1));

        // The bottom item's panel intersects only the far right of A's
        // title. The rest of the erased text is ordinary desktop, not A.
        let mut offset = grid(p(20, 7), p(114, 157));
        offset.grid = false;
        install(
            vec![monitor(0, 460, 280, 144)],
            offset,
            Some(12),
            false,
            true,
        )?;
        let empty = p(57, 110);
        let origin = p(151, 194);
        let first = frame(0);
        assert!(first.label.contains(empty));
        assert_eq!(app.provider_name(empty), A);
        click(&app, WM_LBUTTONDOWN, origin)?;
        paint()?;
        let panel = frame(1).bounds;
        assert!(panel.left > empty.x && panel.left < first.label.right);
        assert_eq!(frame(1).layer, Layer::Unfolded);
        println!(
            "partial overlap A={:?} B={panel:?} blank={empty:?} hit={:?} UIA={}",
            first.label,
            app.state.borrow().desktop.hit(empty),
            app.provider_name(empty)
        );
        assert_eq!(app.state.borrow().desktop.hit(empty), None);
        assert_eq!(app.provider_name(empty), "桌面");
        assert_eq!(frame(0).icon, first.icon);
        assert_eq!(app.provider_name(center(first.icon)), A);
        assert_eq!(app.provider_name(center(frame(1).label)), B);
        for (msg, flags) in [(WM_RBUTTONDOWN, 2), (WM_LBUTTONDOWN, 1)] {
            button(&app, msg, flags, empty);
            assert!(app.state.borrow().desktop.pressed().is_none());
            assert!(app.state.borrow().mouse().pending_click().is_none());
            app.cancel();
        }
        button(&app, WM_LBUTTONDOWN, 1, origin);
        app.state.borrow_mut().desktop.move_to(empty);
        assert_eq!(app.state.hit(empty, true), Hit::Layout);
        app.cancel();
        check::send_owned(app.hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize, 1);
        assert_eq!(app.provider_name(empty), A);
        assert_eq!(app.state.borrow().desktop.hit(empty), Some(0));

        // Keep exactly the coordinates from before selection, including
        // when a real paint is interleaved before the next button message.
        for (second, name) in [(WM_LBUTTONDBLCLK, "fast"), (WM_LBUTTONDOWN, "slow")] {
            install(
                vec![monitor(0, 460, 280, 144)],
                grid(p(250, 7), p(250, 157)),
                Some(12),
                false,
                true,
            )?;
            let at = p(287, 249);
            let before = frame(1);
            assert!(before.label.contains(at));
            button(&app, WM_MOUSEMOVE, 0, at);
            click(&app, WM_LBUTTONDOWN, at)?;
            paint()?;
            assert_eq!(frame(1).label, before.label);
            assert_eq!(app.provider_name(at), B);
            INPUT.set(Some(Input {
                initial: B,
                selected: B.encode_utf16().count(),
                typed: "",
                key: Some(VK_ESCAPE),
            }));
            CAPTURE.set(Some(evidence.join(format!("{name}.png"))));
            click(&app, second, at)?;
            assert!(CAPTURE.take().is_none());
            assert_eq!(frame(1).icon, before.icon);
            assert_eq!(fs::read(dir.join(B)).unwrap(), B.as_bytes());
            println!("PASS {name} (287,249) twice -> native EDIT -> Esc, same image and file");
        }
        for dpi in [144, 240] {
            for visible in [true, false] {
                install(
                    vec![monitor(0, 230, 190, 96), monitor(230, 460, 190, dpi)],
                    NativeLayout {
                        points: vec![Some(p(14, 4)), Some(p(244, 4))],
                        icon: 48,
                        step: p(77, 100),
                        grid: true,
                        auto: false,
                    },
                    None,
                    true,
                    visible,
                )?;
                let at = p(268, 20);
                assert_eq!(center(frame(1).icon), at);
                button(&app, WM_MOUSEMOVE, 0, at);
                let checkbox = frame(1).checkbox.unwrap();
                assert!(!checkbox.contains(at));
                click(&app, WM_LBUTTONDOWN, at)?;
                button(&app, WM_LBUTTONDBLCLK, 1, at);
                assert!(matches!(
                    app.state.borrow().mouse().pending_click(),
                    Some(Click::Open(_))
                ));
                app.cancel(); // never launch
                button(&app, WM_LBUTTONDOWN, 1, center(checkbox));
                assert!(app.state.borrow().desktop.pressed().is_none());
                button(&app, WM_LBUTTONUP, 0, center(checkbox));
                assert!(!frame(1).selected);
                // Use the pressure fixture's local-only drag gate.
                app.state.borrow_mut().layered = true;
                button(&app, WM_MOUSEMOVE, 0, at);
                button(&app, WM_LBUTTONDOWN, 1, at);
                button(&app, WM_MOUSEMOVE, 1, p(298, 50));
                assert!(app.state.borrow().desktop.dragging());
                app.cancel();
                app.state.borrow_mut().layered = false;
                println!("PASS 96→{dpi} labels={visible} open intent, corner toggle, centre drag");
            }
        }
        app.check_error()
    })
}

#[test]
fn compact_gap_clicks_in_a_private_window() -> AppResult<()> {
    fixture::project_target()?;
    check::menus::process::private_test(|| {
        let evidence = fixture::fresh_dir("gap-edit")?;
        let p = |x, y| Point { x, y };
        for (grid, y, pt, names) in [
            (false, [98, 206], 12, ["报告.txt", "记录.txt"]),
            (true, [7, 157], 24, ["甲", "乙"]),
        ] {
            let dir = fixture::fresh_dir("gap-files")?;
            let app = preview(&dir, &names.map(|s| (s, s)))?;
            let frame = |i| app.state.borrow().desktop.icon_frame(i);
            let seed = NativeLayout {
                points: y.map(|top| Some(p(20, top))).into(),
                icon: 74,
                step: p(115, 150),
                grid,
                auto: false,
            };
            let monitor = crate::screens::Monitor {
                id: "gap".into(),
                work: Rect {
                    left: 0,
                    right: 230,
                    top: 0,
                    bottom: y[1] + 74,
                },
                dpi: 144,
            };
            for (second, speed) in [(WM_LBUTTONDBLCLK, "fast"), (WM_LBUTTONDOWN, "slow")] {
                install_native(
                    &app,
                    vec![monitor.clone()],
                    seed.clone(),
                    Some(pt),
                    false,
                    true,
                )?;
                for (id, name) in names.into_iter().enumerate() {
                    if grid {
                        button(&app, WM_MOUSEMOVE, 0, center(frame(id).icon));
                        app.paint(None)?;
                        let empty = p(57, if id == 0 { 152 } else { 89 });
                        assert_eq!(app.provider_name(empty), "桌面");
                    }
                    let before = frame(id);
                    let at = p(57, if grid { 115 } else { [82, 190][id] });
                    assert_eq!(before.lines.concat(), name);
                    assert!(before.label.contains(at));
                    button(&app, WM_MOUSEMOVE, 0, at);
                    assert_eq!(app.provider_name(at), name);
                    click(&app, WM_LBUTTONDOWN, at)?;
                    app.paint(None)?;
                    assert_eq!(frame(id).label, before.label);
                    assert_eq!(app.provider_name(at), name);
                    button(&app, second, 1, at);
                    assert!(matches!(
                        app.state.borrow().mouse().pending_click(),
                        Some(Click::Rename(_))
                    ));
                    INPUT.set(Some(Input {
                        initial: name,
                        selected: if grid { 1 } else { 2 },
                        typed: "",
                        key: Some(VK_ESCAPE),
                    }));
                    CAPTURE.set(Some(evidence.join(format!("{pt}-{id}-{speed}.png"))));
                    button(&app, WM_LBUTTONUP, 0, at);
                    app.check_error()?;
                    assert!(INPUT.take().is_none() && CAPTURE.take().is_none());
                    assert!(app.state.borrow().canvas.editing.is_none());
                    assert_eq!(frame(id).icon, before.icon);
                    assert_eq!(fs::read(dir.join(name)).unwrap(), name.as_bytes());
                    println!(
                        "PASS {pt}pt {speed} {at:?} twice: UIA={name}, EDIT → Esc, same image and file"
                    );
                }
            }
        }
        Ok(())
    })
}

#[test]
fn menu_rename_keeps_the_bound_item_after_selection_changes() -> AppResult<()> {
    use crate::command::{Action, Request};

    fixture::project_target()?;
    check::menus::process::private_test(|| {
        let dir = fixture::fresh_dir("menu-rename")?;
        let app = preview(&dir, &[("abc.txt", "abc.txt"), ("other.txt", "other.txt")])?;
        let (root, items, revision) = {
            let mut state = app.state.borrow_mut();
            state.desktop.select_item(0);
            (state.root(), state.targets(), state.revision)
        };
        let request = Request::bind(Action::File(Command::Rename), &root, &items, revision);
        app.state.borrow_mut().desktop.select_item(1);
        INPUT.set(Some(Input {
            initial: "abc.txt",
            selected: 3,
            typed: "renamed",
            key: Some(VK_RETURN),
        }));
        app.perform(Mode::Menu, || app.dispatch(request, None));
        app.check_error()?;
        assert!(INPUT.take().is_none());
        assert!(!dir.join("abc.txt").exists());
        assert_eq!(fs::read(dir.join("renamed.txt")).unwrap(), b"abc.txt");
        assert_eq!(fs::read(dir.join("other.txt")).unwrap(), b"other.txt");
        Ok(())
    })
}

#[test]
fn popup_create_keeps_each_anchor_through_cancel_and_rename() -> AppResult<()> {
    use crate::command::{Action, Request};

    fixture::project_target()?;
    check::menus::process::private_test(|| {
        let dir = fixture::fresh_dir("popup-create")?;
        let app = preview(&dir, &[("other.txt", "other.txt")])?;
        let mut positions = vec![("other.txt", app.state.borrow().desktop.icon_frame(0).icon)];
        let verify = |expected: &[(&str, Rect)], focused: Option<&str>| {
            let s = app.state.borrow();
            assert_eq!(s.items().len(), expected.len());
            for &(leaf, icon) in expected {
                let id = s.desktop.hit(center(icon)).expect("missing icon");
                assert!(s.items()[id].source == dir.join(leaf));
                assert_eq!(s.desktop.icon_frame(id).icon, icon);
            }
            let id = focused.map(|leaf| {
                s.items()
                    .iter()
                    .position(|item| item.source == dir.join(leaf))
                    .unwrap()
            });
            assert_eq!(s.desktop.focus(), id);
            assert!(s.desktop.selection().eq(id));
        };
        for (slot, initial, key, expected) in [
            (4, "新建文件夹", VK_ESCAPE, "新建文件夹"),
            (3, "新建文件夹 (2)", VK_RETURN, "第二个"),
        ] {
            let ctx = app.shelf_context();
            let (root, anchor, mut at) = {
                let s = app.state.borrow();
                // The original icon can occupy slot 4 on a four-row grid.
                let anchor = s
                    .desktop
                    .grid_centers()
                    .filter(|&p| s.desktop.hit(p).is_none())
                    .nth(slot)
                    .ok_or("缺少空白测试格位")?;
                let at = POINT {
                    x: anchor.x - s.layout.bounds.left,
                    y: anchor.y - s.layout.bounds.top,
                };
                (s.root(), anchor, at)
            };
            unsafe { ClientToScreen(app.hwnd, &mut at) }
                .ok()
                .map_err(error)?;
            INPUT.set(Some(Input {
                initial,
                selected: initial.encode_utf16().count(),
                typed: "第二个",
                key: Some(key),
            }));
            let action = Action::New(menu::create::Kind::Folder);
            let request = Request::bind(action, &root, &[], ctx.revision);
            app.perform(Mode::Menu, || app.dispatch(request, Some((ctx, at))));
            app.check_error()?;
            if let Some(e) = app.last_error.take() {
                return Err(e.into());
            }
            assert!(INPUT.take().is_none());
            assert_eq!(unsafe { GetFocus() }, app.hwnd);
            let s = app.state.borrow();
            let id = s.desktop.focus().ok_or("新建后无焦点")?;
            assert!(s.desktop.selection().eq([id]));
            assert_eq!(s.desktop.context_point(), Some(anchor));
            assert!(s.items()[id].source == dir.join(expected));
            assert!(dir.join(expected).is_dir());
            positions.push((expected, s.desktop.icon_frame(id).icon));
            drop(s);
            verify(&positions, Some(expected));
            crate::window::refresh::reverse_relist(&app)?;
            verify(&positions, Some(expected));
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        assert!(dir.join("新建文件夹").is_dir());
        for removed in ["新建文件夹", "第二个"] {
            fs::remove_dir(dir.join(removed)).map_err(|e| e.to_string())?;
            positions.retain(|&(leaf, _)| leaf != removed);
            app.rescan(true)?;
            verify(&positions, (removed != "第二个").then_some("第二个"));
        }
        Ok(())
    })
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

// Drive the owner's actual idle guard with each input snapshot.
fn warning_tick(app: &Window, down: Option<VIRTUAL_KEY>) -> AppResult<()> {
    assert!(crate::session::isolated() && !app.files.live());
    check::menus::with_keys(down.as_slice(), || {
        let watched = [VK_RETURN, VK_SPACE, VK_LBUTTON, VK_RBUTTON];
        let actual = watched.map(check::menus::key_down);
        let expected = watched.map(|key| down == Some(key));
        assert_eq!(actual, expected, "private warning key state");
        check::send_owned(app.hwnd, WM_TIMER, 1, 0);
    });
    app.check_error()
}

fn confirm_extension_changes() -> AppResult<()> {
    let evidence = fixture::fresh_dir("inline-rename-warning")?;
    for (answer, new, key, held) in [
        (Answer::Reject, "abc.md", Some(VK_RETURN), VK_RETURN),
        (Answer::Close, "abc", None, VK_RBUTTON),
        (Answer::Invalidate, "abc.md", Some(VK_RETURN), VK_SPACE),
        (Answer::Accept, "abc.md", None, VK_LBUTTON),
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
        warning_tick(&app, Some(held))?;
        assert!(app.pending_rename.borrow().is_some());
        assert!(PROMPT.get().is_some() && PROMPT_RESULT.with_borrow(Option::is_none));
        warning_tick(&app, None)?;
        PROMPT_RESULT.take().ok_or_else(|| {
            format!(
                "warning not presented after releasing {held:?}: {answer:?}, pending={}, activity={:?}, error={:?}",
                app.pending_rename.borrow().is_some(),
                app.activity,
                app.last_error.borrow(),
            )
        })??;
        let accepted = matches!(answer, Answer::Accept);
        assert_eq!(dir.join(new).exists(), accepted);
        assert_eq!(dir.join("abc.txt").exists(), !accepted);
        assert_eq!(fs::read(dir.join("other.txt")).unwrap(), b"other.txt");
        assert_eq!(
            fs::read(dir.join(if accepted { new } else { "abc.txt" })).unwrap(),
            b"abc.txt"
        );
        assert!(app.pending_rename.borrow().is_none());
        println!(
            r#"{{"rename":"idle_warning","deferred_vk":{},"released":true,"answer":"{answer:?}","committed":{accepted}}}"#,
            held.0
        );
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
        return Err(e.into());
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
    assert_eq!(app.state.borrow().items()[0].source, renamed);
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
        let result = match app.state.borrow().mouse().pending_click() {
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
        app.state.borrow().mouse().pending_click(),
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
    // A selected title with an unresolved identity cannot start rename.
    let missing = preview_items(vec![Item {
        name: "missing.txt".into(),
        source: dir.join("missing.txt").into(),
    }])?;
    let label = center(missing.state.borrow().desktop.icon_frame(0).label);
    click(&missing, WM_LBUTTONDOWN, label)?;
    assert!(missing.state.borrow().bind(0).version.is_none());
    assert!(missing.state.borrow().desktop.selection().eq([0]));
    assert_eq!(intent(&missing, WM_LBUTTONDOWN, 1, label), "select");
    assert_eq!(intent(&missing, WM_LBUTTONDBLCLK, 1, label), "open");
    missing.check_error()?;
    println!(
        "PASS image double-click and single-click policy retain open intent; modifiers, checkbox, group, read-only, drag do not rename"
    );
    app.check_error()
}

#[test]
fn ordinary_list_and_columns_edit_the_visible_name_in_place() -> AppResult<()> {
    use crate::{
        screens::Monitor,
        shelf::{Layout as Shape, Workspace},
    };
    check::menus::process::private_test(|| {
        for shape in [Shape::List, Shape::Columns] {
            let root = fixture::fresh_dir("shelf-row")?;
            let path = root.join("cellgui");
            fs::create_dir(&path).unwrap();
            let app = Window::new(
                vec![Item {
                    name: "cellgui".into(),
                    source: path.clone().into(),
                }],
                false,
            )?;
            let (p, label) = {
                let mut s = app.state.borrow_mut();
                let bounds = Rect {
                    left: 0,
                    top: 0,
                    right: 960,
                    bottom: 600,
                };
                s.resize(Layout {
                    bounds,
                    monitors: vec![Monitor {
                        id: "test".into(),
                        work: bounds,
                        dpi: 144,
                    }],
                })?;
                let mut ws = Workspace::default();
                let panel = ws.create(
                    shape,
                    "资料",
                    crate::shelf::Placement {
                        screen: "test".into(),
                        x: 30,
                        y: 36,
                        width: 372,
                        height: 288,
                    },
                )?;
                let target = ws.panel_mut(panel).unwrap();
                target.style.font_size = 16;
                let tab = target.active;
                ws.move_items(s.desktop.layout_items(), &[0], Some(tab), 0)?;
                s.install_test_shelf(&root, ws, false)?;
                let slot = s.desktop.board.slot(0).unwrap();
                (slot.icon.middle(), slot.label.unwrap())
            };
            click(&app, WM_LBUTTONDOWN, p)?;
            check_row_edit(&app, &root, label, 24)?;
            for (file, typed) in [
                (
                    "row-long.png",
                    "这是一份超长的项目名称包含中文与空格 2026 年度项目资料整理归档版本-最终稿",
                ),
                (
                    "row-short.png",
                    "临时文件名称很长\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}",
                ),
            ] {
                INPUT.set(Some(Input {
                    initial: "cellgui",
                    selected: 7,
                    typed,
                    key: Some(VK_ESCAPE),
                }));
                CAPTURE.set(Some(root.join(file)));
                ROW.set(Some((label, 24)));
                check::send_owned(app.hwnd, WM_KEYDOWN, VK_F2.0 as usize, 0);
                if let Some(e) = app.last_error.take() {
                    return Err(e.into());
                }
                assert!(ROW.take().is_none() && INPUT.take().is_none());
            }
            assert!(path.is_dir());
        }
        Ok(())
    })
}
