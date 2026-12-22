//! Dense captions on a private preview. Simulated work area and scale;
//! all pictures come from our preview HWND and its native EDIT.
use super::*;
use crate::{fixture, model::metrics, snapshot::Bound};
use crate::{
    render::{Background, Canvas},
    window::State,
};
use std::{os::windows::io::OwnedHandle, path::PathBuf};
use windows::Win32::{Graphics::Gdi::*, UI::Controls::EM_GETRECT};

thread_local! {
    static RECORD: Cell<Option<PathBuf>> = const { Cell::new(None) };
    static EDIT_SIZE: Cell<Option<(i32,i32,i32)>> = const { Cell::new(None) };
}

pub(super) fn record_editor(hwnd: HWND) -> AppResult<()> {
    let Some(path) = RECORD.take() else {
        return Ok(());
    };
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).map_err(error)?;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL), &mut info)
            .ok()
            .map_err(error)?;
        let work = info.rcWork;
        verify!(
            r.left >= work.left
                && r.right <= work.right
                && r.top >= work.top
                && r.bottom <= work.bottom
        );
        let mut dib = Dib::new(r.right - r.left, r.bottom - r.top)?;
        SendMessageW(
            hwnd,
            WM_PRINT,
            Some(WPARAM(dib.dc.0 as usize)),
            Some(LPARAM(
                (PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
            )),
        );
        dib.image().save(&path)?;
        let font = SendMessageW(hwnd, WM_GETFONT, None, None);
        let mut lf = LOGFONTW::default();
        let h = HGDIOBJ(font.0 as _);
        verify!(GetObjectW(h, size_of::<LOGFONTW>() as i32, Some((&raw mut lf).cast())) > 0);
        SelectObject(dib.dc, h);
        let mut tm = TEXTMETRICW::default();
        GetTextMetricsW(dib.dc, &mut tm).ok().map_err(error)?;
        SendMessageW(hwnd, EM_GETRECT, None, Some(LPARAM((&raw mut r) as isize)));
        EDIT_SIZE.set(Some((-lf.lfHeight, tm.tmHeight, r.bottom - r.top)));
    }
    Ok(())
}

pub(crate) const STEM: &str = "项目e\u{301}🚲年度预算报告第一轮长名称相同前缀不同扩展名终稿";
const COUNT: usize = 27;
const LAST: usize = COUNT - 1;

fn panel(w: i32, h: i32) -> Layout {
    let bounds = Rect {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    Layout {
        bounds,
        monitors: vec![Monitor {
            id: "preview".into(),
            work: bounds,
            dpi: 144,
        }],
    }
}

fn case(
    p: &Probe,
    name: &str,
    expect: &str,
    file: &str,
    run: impl FnOnce() -> AppResult<String>,
) -> AppResult<()> {
    let folder = p
        .dir
        .file_name()
        .ok_or("missing dense evidence")?
        .to_string_lossy();
    report(
        "dense",
        name,
        expect,
        &format!("target/{folder}/{file}"),
        run,
    )
}

fn inspect(p: &Probe, name: &str, expected: Option<usize>) -> AppResult<()> {
    case(
        p,
        name,
        if expected.is_some() {
            "readable_full_dpi_cell_hits"
        } else {
            "no_caption_or_residue"
        },
        name,
        || {
            p.capture(name)?;
            let tree = p.window.access_data().ok_or("missing UIA snapshot")?;
            let mut state = p.window.state.borrow_mut();
            let bounds = state.canvas.bounds;
            let mut fresh = Canvas::new(bounds, Background::Preview)?;
            fresh.contrast = state.canvas.contrast;
            let State {
                desktop, images, ..
            } = &mut *state;
            fresh.draw(desktop, images, unsafe { GetFocus() } == p.window.hwnd)?;
            verify!(fresh.dib.pixels() == state.canvas.dib.pixels());
            let State {
                desktop, canvas, ..
            } = &*state;
            let items = state.items();
            verify!(canvas.caption().map(|c| c.id) == expected);
            let Some(c) = canvas.caption() else {
                return Ok("fresh_pixels_no_caption".into());
            };
            let (id, rect) = (c.id, c.rect);
            let r = desktop.icon_frame(id);
            let entry = tree
                .icons
                .iter()
                .find(|i| i.index == id)
                .ok_or("missing UIA item")?;
            verify!(
                entry.name == items[id].name
                    && entry.rect == r.bounds
                    && entry.selected == r.selected
                    && entry.focused == r.focused
            );
            verify!(
                rect.left >= bounds.left
                    && rect.top >= bounds.top
                    && rect.right <= bounds.right
                    && rect.bottom <= bounds.bottom
            );
            verify!(
                c.dpi == 144 && r.dpi < c.dpi && rect.bottom - rect.top >= metrics(c.dpi).font_px
            );
            for frame in desktop.frames() {
                let center = center(frame.icon);
                verify!(!rect.contains(center) && desktop.hit(center) == Some(frame.id));
            }
            if id < 2 {
                verify!(
                    c.text.starts_with("项目e\u{301}🚲")
                        && c.text.contains('…')
                        && c.text
                            .ends_with(if id == 0 { "终稿.txt" } else { "终稿.csv" })
                );
            } else {
                verify!(c.text == items[id].name);
            }
            let label = c.text.clone();
            let ink = state
                .canvas
                .dib
                .pixels()
                .chunks_exact(bounds.right as usize)
                .skip(rect.top as usize)
                .take((rect.bottom - rect.top) as usize)
                .flat_map(|row| &row[rect.left as usize..rect.right as usize])
                .filter(|&&pixel| pixel & 0xffffff >= 0xcccccc)
                .count();
            verify!(ink >= 20);
            Ok(format!(
                "id={id} grid={} font={} hits={COUNT} text={label} rect={},{},{},{} ink={ink}",
                r.dpi,
                metrics(144).font_px,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom
            ))
        },
    )
}

pub(crate) fn run(root: &Path, launch: impl FnOnce() -> AppResult<OwnedHandle>) -> AppResult<()> {
    verify!(isolated() && root.parent() == Some(fixture::target()?.as_path()));
    let _root = Bound::directory(root)?.lock_directory()?;
    let dir = root.join("sample");
    fs::create_dir(&dir).map_err(io)?;
    let _items = Bound::directory(&dir)?.lock_directory()?;
    let mut items = Vec::new();
    for id in 0..COUNT {
        let name = match id {
            0 => format!("{STEM}.txt"),
            1 => format!("{STEM}.csv"),
            LAST => "改名项.txt".into(),
            _ => format!("样本{id:02}.txt"),
        };
        let path = dir.join(&name);
        fs::write(&path, [id as u8]).map_err(io)?;
        items.push(Item {
            name,
            source: path.into_os_string(),
        });
    }
    let p = Probe {
        window: Window::new(items, false)?,
        dir: root,
    };
    p.window.state.borrow_mut().single_click = false;
    p.show()?;
    println!(
        r#"{{"check":"dense","work":"simulated","physical_dpi":144,"items":{COUNT},"input":"directed_messages","evidence":"target/{}"}}"#,
        root.file_name().unwrap().to_string_lossy()
    );
    p.relayout(panel(428, 182))?;
    p.ready()?;
    inspect(&p, "idle.png", None)?;
    p.mouse(WM_MOUSEMOVE, center(p.frame(1).icon), 0);
    inspect(&p, "hover-only.png", Some(1))?;
    p.send(windows::Win32::UI::Controls::WM_MOUSELEAVE, 0, 0);
    inspect(&p, "leave.png", None)?;
    accessibility::observe(root, launch, true, || exercise(&p, &dir))?;
    p.no_error()
}

fn publish(p: &Probe, tag: &str) -> AppResult<()> {
    unsafe {
        RedrawWindow(
            Some(p.window.hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_UPDATENOW,
        )
        .ok()
        .map_err(error)?;
    }
    accessibility::publish_tree(p, tag)
}

fn exercise(p: &Probe, dir: &Path) -> AppResult<()> {
    let pt = Point { x: 68, y: 36 };
    let hit = || p.window.state.borrow().desktop.hit(pt);
    verify!(hit() == Some(5));
    p.mouse(WM_MOUSEMOVE, pt, 0);
    p.stroke(VK_HOME, &[])?;
    p.expect(0, &[0])?;
    inspect(p, "top.png", Some(0))?;
    verify!(p.frame(0).dpi == 58);
    case(
        p,
        "stationary",
        "left_and_right_hit_caption_0_not_underlying_5",
        "covered-click.png",
        || {
            let before = hit();
            let original = dir.join(format!("{STEM}.txt"));
            let identity = snapshot::stamp(original.as_os_str()).ok_or("missing caption sample")?;
            RECORD.set(Some(p.dir.join("covered-edit.png")));
            EDIT.set(Some(EditPlan {
                stem: STEM,
                commit: false,
            }));
            p.mouse(WM_LBUTTONDOWN, pt, 1);
            p.capture("covered-down.png")?;
            let held = p.window.state.borrow().desktop.pressed();
            verify!(EDIT.get().is_some());
            p.mouse(WM_LBUTTONUP, pt, 0);
            p.capture("covered-click.png")?;
            let selected = p.selected();
            println!(
                r#"{{"dense":"stationary","before":{},"down":{},"up":{selected:?}}}"#,
                before.unwrap_or(usize::MAX),
                held.unwrap_or(usize::MAX)
            );
            p.expect(0, &[0])?;
            verify!(EDIT.get().is_none() && !VERIFY.get());
            let (font, line, height) = EDIT_SIZE.take().ok_or("missing caption editor")?;
            verify!(font == metrics(144).font_px && line <= height);
            verify!(p.window.state.borrow().items()[0].source == original);
            verify!(fs::read(&original).map_err(io)? == [0]);
            verify!(snapshot::stamp(original.as_os_str()).is_some_and(|v| identity.same_file(&v)));
            verify!(!dir.join("中文名称.txt").try_exists().map_err(io)?);
            p.stroke(VK_HOME, &[])?;
            let external = publish(p, "dense-top");
            if before != Some(0) || held != Some(0) || selected != [0] {
                return Err(format!(
                    "caption=0; hit={before:?} pressed={held:?} selected={selected:?}"
                ));
            }
            external?;
            p.mouse(WM_MOUSEMOVE, pt, 0);
            inspect(p, "covered-hover.png", Some(0))?;
            p.mouse(WM_RBUTTONDOWN, pt, 2);
            inspect(p, "covered-right.png", Some(0))?;
            verify!(p.window.state.borrow().desktop.pressed() == Some(0));
            p.send(WM_CANCELMODE, 0, 0);
            p.expect(0, &[0])?;
            p.mouse(WM_MOUSEMOVE, center(p.frame(5).icon), 0);
            inspect(p, "walk-to-neighbor.png", Some(5))?;
            Ok(format!(
                "left/right/hover=0; EDIT=0 font={font} Esc=same_id_and_bytes; walked_to_center=5; UIA=0"
            ))
        },
    )?;
    p.stroke(VK_DOWN, &[VK_CONTROL])?;
    p.expect(1, &[0])?;
    inspect(p, "ctrl.png", Some(1))?;
    p.mouse(WM_MOUSEMOVE, center(p.frame(LAST).icon), 0);
    inspect(p, "hover.png", Some(LAST))?;
    p.stroke(VK_UP, &[VK_CONTROL])?;
    inspect(p, "pointer-to-key.png", Some(0))?;
    p.click(1, 0);
    p.expect(1, &[1])?;
    inspect(p, "neighbor.png", Some(1))?;
    unsafe {
        let _ = SetFocus(None);
    }
    verify!(unsafe { GetFocus() } != p.window.hwnd);
    inspect(p, "blur.png", None)?;
    unsafe {
        let _ = SetFocus(Some(p.window.hwnd));
    }
    p.stroke(VK_HOME, &[])?;
    let from = center(p.frame(0).icon);
    p.mouse(WM_LBUTTONDOWN, from, 1);
    // Exercise only local feedback, never enter an OLE drag or poll global buttons.
    p.window.state.borrow_mut().desktop.move_to(Point {
        x: from.x + 80,
        y: from.y + 40,
    });
    verify!(p.window.state.borrow().desktop.dragging());
    inspect(p, "drag.png", None)?;
    p.send(WM_CANCELMODE, 0, 0);
    verify!(unsafe { GetCapture() } != p.window.hwnd);
    inspect(p, "cancel.png", None)?;
    p.stroke(VK_HOME, &[])?;
    p.stroke(VK_ESCAPE, &[])?;
    inspect(p, "escape.png", None)?;
    p.stroke(VK_HOME, &[])?;
    p.relayout(panel(264, 114))?;
    p.ready()?;
    inspect(p, "reflow.png", None)?;
    p.stroke(VK_END, &[])?;
    let bottom = p
        .window
        .state
        .borrow()
        .desktop
        .focus()
        .ok_or("missing bottom item")?;
    verify!(p.frame(bottom).dpi == 36 && p.frame(bottom).icon.top > 70);
    inspect(p, "bottom.png", Some(bottom))?;
    p.window
        .state
        .borrow_mut()
        .desktop
        .apply(crate::model::LayoutAction::Visible)?;
    verify!(p.frames().is_empty());
    inspect(p, "hidden.png", None)?;
    p.window
        .state
        .borrow_mut()
        .desktop
        .apply(crate::model::LayoutAction::Visible)?;
    inspect(p, "shown.png", None)?;
    p.click(LAST, 0);
    p.expect(LAST, &[LAST])?;
    inspect(p, "floor.png", Some(LAST))?;
    case(
        p,
        "dense_edit",
        "Chinese_rename_same_identity_physical_font",
        "edit.png",
        || {
            let before = dir.join("改名项.txt");
            let after = dir.join("中文名称.txt");
            let old = snapshot::stamp(before.as_os_str()).ok_or("missing sample")?;
            RECORD.set(Some(p.dir.join("edit.png")));
            EDIT.set(Some(EditPlan {
                stem: "改名项",
                commit: true,
            }));
            p.stroke(VK_F2, &[])?;
            let (font, line, height) = EDIT_SIZE.take().ok_or("editor not observed")?;
            verify!(!before.exists() && fs::read(&after).map_err(io)? == [LAST as u8]);
            verify!(snapshot::stamp(after.as_os_str()).is_some_and(|v| old.same_file(&v)));
            verify!(font == metrics(144).font_px && line <= height);
            let renamed = p
                .window
                .state
                .borrow()
                .items()
                .iter()
                .position(|i| i.source == after)
                .ok_or("missing renamed model item")?;
            p.expect(renamed, &[renamed])?;
            publish(p, "dense-renamed")?;
            Ok(format!(
                "中文名称.txt font={font} line={line} text_height={height}"
            ))
        },
    )
}
