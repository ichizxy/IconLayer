//! Four fresh GUI processes share only an exclusive set of generated files
//! and a versioned fixture store. Topology is simulated; HWND input and files are real.
use super::menus::process::{DENSE, RECOVER, RELOAD, WRITE};
use super::*;
use crate::{
    menu::{
        self, Mode,
        probe::{self, integration},
    },
    model::{IconSize, LayoutAction as A, Sort, View},
    snapshot::Bound,
};
use std::{fs, io::Write, time::UNIX_EPOCH};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
pub(crate) mod previews;

const NAMES: [&str; 4] = ["zulu.log", "alpha.txt", "echo.txt", "beta.csv"];
const RENAMED: &str = "delta.log";
const HOME: [Point; 4] = [
    Point { x: -302, y: 104 },
    Point { x: 355, y: 263 },
    Point { x: 518, y: 304 },
    Point { x: 528, y: 127 },
];

fn io(e: std::io::Error) -> String {
    format!("布局夹具：{:?}", e.kind())
}
fn create(path: &Path, bytes: &[u8]) -> AppResult<fs::File> {
    let mut f = fs::File::create_new(path).map_err(io)?;
    f.write_all(bytes).map_err(io)?;
    Ok(f)
}
fn topology(left: bool, swap: bool, dpi: u32) -> Layout {
    let mut monitors = vec![Monitor {
        id: "preview".into(),
        work: Rect {
            left: 0,
            top: 0,
            right: 780,
            bottom: 490,
        },
        dpi: 96,
    }];
    if left {
        monitors.push(Monitor {
            id: "alt".into(),
            work: Rect {
                left: -412,
                top: -52,
                right: 0,
                bottom: 414,
            },
            dpi,
        });
    }
    if swap {
        monitors.reverse();
    }
    Layout {
        bounds: Rect {
            left: if left { -412 } else { 0 },
            top: if left { -52 } else { 0 },
            right: 780,
            bottom: 530,
        },
        monitors,
    }
}
fn key(p: &Probe, key: VIRTUAL_KEY, ctrl: bool) -> AppResult<()> {
    let mut prior = [0u8; 256];
    unsafe {
        GetKeyboardState(&mut prior).map_err(crate::shell::error)?;
        let mut keys = [0; 256];
        keys[VK_CONTROL.0 as usize] = if ctrl { 128 } else { 0 };
        SetKeyboardState(&keys).map_err(crate::shell::error)?;
        p.send(WM_KEYDOWN, key.0 as usize, 1);
        SetKeyboardState(&prior).map_err(crate::shell::error)?;
    }
    p.no_error()
}
fn view(p: &Probe) -> View {
    p.window.state.borrow().desktop.view()
}
fn wheel(p: &Probe, delta: i16, control: bool) -> AppResult<()> {
    p.send(
        WM_MOUSEWHEEL,
        ((delta as u16 as usize) << 16) | if control { 8 } else { 0 },
        0,
    );
    p.no_error()
}
fn case(
    p: &Probe,
    name: &str,
    expected: &str,
    work: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    let started = Instant::now();
    let picture = format!("{name}.png");
    let checked = work().and_then(|()| {
        p.no_error()?;
        verify!(unsafe { GetCapture() }.is_invalid());
        validate(p)?;
        p.ready()
    });
    let captured = p.capture(&picture);
    let result = checked.and(captured);
    let status = if result.is_ok() { "pass" } else { "fail" };
    let reason = result.as_ref().err().map(String::as_str).unwrap_or("");
    let selected = p.selected();
    let coords: Vec<_> = p
        .frames()
        .iter()
        .map(|f| {
            let pt = center(f.icon);
            [f.id as i32, pt.x, pt.y, f.dpi as i32]
        })
        .collect();
    let state = p.window.state.borrow();
    let focus = state.desktop.focus().map_or(-1, |id| id as i32);
    let dir = p.dir.file_name().unwrap().to_string_lossy();
    println!(
        r#"{{"layout":"{name}","expected":"{expected}","actual":{{"view":"{:?}","id_xy_dpi":{coords:?},"focus":{focus},"selection":{selected:?}}},"status":"{status}","reason":{reason:?},"ms":{},"evidence":"target/{dir}/{picture}"}}"#,
        state.desktop.view(),
        started.elapsed().as_millis()
    );
    result
}
fn validate(p: &Probe) -> AppResult<()> {
    let state = p.window.state.borrow();
    let frames = state.desktop.frames();
    let ids: BTreeSet<_> = frames.iter().map(|f| f.id).collect();
    if state.desktop.view().visible {
        verify!(state.items().len() == 4 && ids.len() == 4 && frames.len() == 4);
        for f in &frames {
            verify!(!f.ghost && state.desktop.hit(center(f.icon)) == Some(f.id));
            for other in &frames {
                let (x, y) = (f.bounds, other.bounds);
                verify!(
                    f.id == other.id
                        || x.right <= y.left
                        || y.right <= x.left
                        || x.bottom <= y.top
                        || y.bottom <= x.top
                );
            }
        }
    } else {
        verify!(frames.is_empty() && state.desktop.selection().next().is_none());
    }
    Ok(())
}
fn menu(p: &Probe, mode: Mode, name: &str, action: &'static str) -> AppResult<()> {
    p.window.start_theme(mode);
    probe::drive(p.dir, &format!("menu-{name}"), Some(action), None, || {
        p.right(None, false)
    })?;
    verify!(p.dir.join(format!("menu-{name}.png")).is_file());
    Ok(())
}
fn drag(p: &Probe, id: usize, dst: Point) -> AppResult<()> {
    let start = center(p.frame(id).icon);
    p.mouse(WM_LBUTTONDOWN, start, 1);
    p.mouse(WM_MOUSEMOVE, dst, 1);
    p.mouse(WM_LBUTTONUP, dst, 0);
    p.no_error()?;
    let actual = center(p.frame(id).icon);
    verify!(actual == dst && p.frame(id).focused && p.selected() == [id]);
    verify!(unsafe { GetCapture() }.is_invalid());
    validate(p)
}
fn interactive(p: &Probe, dir: &Path) -> AppResult<()> {
    p.show()?;
    p.click(1, 0);
    for (mode, tag, expected_sort, expected_order) in [
        (Mode::Builtin, "name", Sort::Name, [1, 3, 2, 0]),
        (Mode::Custom, "type", Sort::Type, [3, 0, 1, 2]),
        (Mode::Builtin, "size", Sort::Size, [1, 3, 2, 0]),
        (Mode::Custom, "modified", Sort::Modified, [2, 0, 3, 1]),
    ] {
        case(
            p,
            tag,
            "ordered by fixed metadata; selection + focus unchanged",
            || {
                menu(p, mode, tag, tag)?;
                let mut frames = p.frames();
                frames.sort_by_key(|f| (f.icon.left, f.icon.top));
                verify!(frames.iter().map(|f| f.id).eq(expected_order));
                verify!(
                    p.selected() == [1]
                        && p.frame(1).focused
                        && view(p).sort == Some(expected_sort)
                );
                Ok(())
            },
        )?;
    }
    case(
        p,
        "wheel",
        "no modifier ignored, two half steps zoom, 32/48/64 DIP and undo",
        || {
            let icon = || p.frame(1).icon.right - p.frame(1).icon.left;
            let medium = icon();
            wheel(p, 120, false)?;
            wheel(p, 60, true)?;
            verify!(icon() == medium);
            wheel(p, 60, true)?;
            verify!(view(p).size == IconSize::Large && icon() > medium);
            wheel(p, -240, true)?;
            verify!(view(p).size == IconSize::Small && icon() < medium);
            key(p, VK_Z, true)?;
            verify!(view(p).size == IconSize::Large);
            key(p, VK_Y, true)?;
            verify!(view(p).size == IconSize::Small);
            menu(p, Mode::Custom, "medium", "medium")?;
            verify!(view(p).size == IconSize::Medium && icon() == medium);
            Ok(())
        },
    )?;
    case(
        p,
        "history",
        "F2 history replaces layout, changed size takes priority over file redo",
        || {
            p.click(0, 0);
            let before = dir.join(NAMES[0]);
            let after = dir.join("renamed.log");
            probe::drive(p.dir, "edit", None, Some("renamed.log"), || {
                key(p, VK_F2, false)
            })?;
            verify!(
                after.is_file()
                    && !before.exists()
                    && !p.window.state.borrow().desktop.can_apply(A::Undo)
            );
            key(p, VK_Z, true)?;
            verify!(before.is_file() && !after.exists());
            wheel(p, 120, true)?;
            menu(p, Mode::Builtin, "undo", "undo")?;
            menu(p, Mode::Custom, "redo", "redo")?;
            verify!(view(p).size == IconSize::Large && before.is_file() && !after.exists());
            Ok(())
        },
    )?;
    case(
        p,
        "auto",
        "automatic layout locks grid and refuses local reposition",
        || {
            menu(p, Mode::Builtin, "auto-on", "auto")?;
            verify!(
                view(p).auto && view(p).grid && !p.window.state.borrow().desktop.can_apply(A::Grid)
            );
            let before = p.frame(0).icon;
            p.mouse(WM_LBUTTONDOWN, center(before), 1);
            p.mouse(WM_LBUTTONUP, Point { x: 475, y: 205 }, 0);
            verify!(p.frame(0).icon == before);
            Ok(())
        },
    )?;
    case(
        p,
        "hidden",
        "icons disappear; no hit, selection, or focused item",
        || {
            menu(p, Mode::Custom, "auto-off", "auto")?;
            verify!(!view(p).auto);
            let at = center(p.frame(0).icon);
            menu(p, Mode::Builtin, "hide", "visible")?;
            let state = p.window.state.borrow();
            verify!(
                !state.desktop.view().visible
                    && state.desktop.hit(at).is_none()
                    && state.desktop.focus().is_none()
            );
            Ok(())
        },
    )?;
    case(p, "shown", "native blank-space menu restores icons", || {
        p.window.start_theme(Mode::Native);
        let plan = integration::Plan {
            mode: Mode::Native,
            native: true,
            source: "view_background",
            action: Some(menu::Action::Layout(A::Visible)),
            before: 4,
        };
        integration::drive(p.window.hwnd, plan, || p.right(None, false))?;
        verify!(view(p).visible);
        Ok(())
    })?;
    case(
        p,
        "offline-show",
        "hidden layer keeps its own display switch without any file provider",
        || {
            menu(p, Mode::Custom, "hide-offline", "visible")?;
            {
                let mut state = p.window.state.borrow_mut();
                let mut layer = crate::render::Canvas::new(
                    state.canvas.bounds,
                    crate::render::Background::Transparent,
                )?;
                let crate::window::State {
                    desktop, images, ..
                } = &mut *state;
                layer.draw(desktop, images, true)?;
                verify!(layer.dib.pixels().iter().all(|&pixel| pixel == 0x0100_0000));
            }
            p.window.check_redirect(None)?;
            key(p, VK_F5, false)?;
            verify!(!p.window.state.borrow().root().valid());
            menu(p, Mode::Custom, "show-offline", "visible")?;
            verify!(view(p).visible && !p.window.state.borrow().root().valid());
            p.window.check_redirect(Some(dir))?;
            key(p, VK_F5, false)?;
            verify!(p.window.state.borrow().root().valid());
            Ok(())
        },
    )?;
    case(p, "manual", "reset defaults then disable grid", || {
        menu(p, Mode::Custom, "reset", "reset")?;
        verify!(view(p) == View::default());
        menu(p, Mode::Builtin, "grid", "grid")?;
        verify!(!view(p).grid);
        Ok(())
    })
}
fn write(p: &Probe, dir: &Path, store: &Path) -> AppResult<()> {
    interactive(p, dir)?;
    // The rename and undo can legitimately reorder the refreshed listing.
    // Bind these four fixture positions by file, not by a stale row number.
    let mut ids = [0; 4];
    for (i, name) in NAMES.iter().enumerate() {
        let path = dir.join(name);
        ids[i] = p
            .window
            .state
            .borrow()
            .items()
            .iter()
            .position(|v| v.source == path.as_os_str())
            .ok_or("布局样本缺失")?;
    }
    println!(r#"{{"layout":"fixture_order","ids_by_original_name":{ids:?}}}"#);
    // Hidden HWND replay allows negative coordinates and never invokes a
    // global OLE drag. Modal validation has separate real popup coverage.
    unsafe {
        let _ = ShowWindow(p.window.hwnd, SW_HIDE);
    }
    case(
        p,
        "two",
        "first free placement on a negative-origin monitor",
        || {
            p.relayout(topology(true, false, 96))?;
            drag(p, ids[0], HOME[0])?;
            drag(p, ids[1], Point { x: -128, y: 212 })?;
            drag(p, ids[2], HOME[2])?;
            drag(p, ids[3], HOME[3])?;
            p.window.save_layout()?;
            Ok(())
        },
    )?;
    case(
        p,
        "scale",
        "DPI changes and primary swap keep screen ownership",
        || {
            p.relayout(topology(true, true, 144))?;
            for (id, &row) in ids.iter().enumerate() {
                let f = p.frame(row);
                verify!(f.dpi == if id < 2 { 144 } else { 96 });
                verify!((f.icon.left < 0) == (id < 2));
            }
            Ok(())
        },
    )?;
    case(
        p,
        "disconnected",
        "unplug, move only second guest, persist while disconnected",
        || {
            p.relayout(topology(false, false, 96))?;
            drag(p, ids[1], HOME[1])?;
            verify!(p.frames().iter().all(|f| f.icon.left >= 0));
            let generation = p.window.save_layout()?;
            verify!(generation > 1 && p.window.save_layout()? == generation);
            create(&store.join(".pending-interrupted"), b"ILYT\x02")?;
            Ok(())
        },
    )
}
fn partial_scan(root: &Path, items: Vec<Item>) -> AppResult<()> {
    // The file is present but its identity cannot be read on the first
    // scan. Commit an unrelated change before retrying, including a restart.
    for retry in [false, true] {
        let p = Probe {
            window: Window::check_layout(items.clone(), root, Some(2))?,
            dir: root,
        };
        p.window.state.borrow_mut().single_click = false;
        let (name, expected) = if retry {
            (
                "stamp-return",
                "F5 verifies identity and restores the original home without selection",
            )
        } else {
            (
                "stamp-missing",
                "unreadable item has no trusted home; a different focus can still be saved",
            )
        };
        case(&p, name, expected, || {
            p.relayout(topology(true, false, 96))?;
            verify!(center(p.frame(2).icon) != HOME[2]);
            verify!(center(p.frame(0).icon) == HOME[0]);
            verify!(p.window.state.borrow().desktop.focus() == Some(if retry { 3 } else { 1 }));
            if retry {
                key(&p, VK_F5, false)?;
                verify!(center(p.frame(2).icon) == HOME[2] && p.selected().is_empty());
                verify!(p.window.state.borrow().desktop.focus() == Some(3));
            }
            let generation = p.window.save_layout()?;
            p.click(if retry { 1 } else { 3 }, 0);
            verify!(p.window.save_layout()? > generation);
            Ok(())
        })?;
    }
    // Leave the store with a pending item, then let the next process
    // encounter a different object at the very same path.
    let window = Window::check_layout(items, root, Some(2))?;
    window.save_layout()?;
    window.check_error()
}

fn positions(p: &Probe) -> AppResult<()> {
    p.relayout(topology(true, false, 96))?;
    verify!(
        view(p)
            == View {
                grid: false,
                ..View::default()
            }
    );
    verify!(p.selected().is_empty());
    let s = p.window.state.borrow();
    for id in 0..4 {
        // Fixture order was deliberately reversed for the relaunch.
        let prior = 3 - id;
        let name = if prior == 0 { RENAMED } else { NAMES[prior] };
        verify!(Path::new(&s.items()[id].source).file_name() == Some(name.as_ref()));
        let actual = center(p.frame(id).icon);
        verify!((actual == HOME[prior]) == (prior != 2));
        verify!((actual.x < 0) == (prior == 0));
    }
    verify!(s.desktop.focus() == Some(2) && s.desktop.selection_anchor() == Some(2));
    verify!(!s.desktop.can_apply(A::Undo) && !s.desktop.can_apply(A::Redo));
    Ok(())
}

fn full() -> Layout {
    let mut layout = topology(true, false, 96);
    layout.bounds.right = 920;
    layout.bounds.bottom = 680;
    layout.monitors[0].work = Rect {
        left: 0,
        top: 0,
        right: 920,
        bottom: 650,
    };
    layout.monitors[0].dpi = 144;
    layout
}

fn dense_move(p: &Probe) -> AppResult<()> {
    unsafe {
        let _ = ShowWindow(p.window.hwnd, SW_HIDE);
    }
    p.relayout(full())?;
    verify!(center(p.frame(0).icon) == Point { x: 57, y: 38 });
    drag(p, 1, Point { x: -220, y: 73 })?;
    let compact = Rect {
        left: 30,
        top: 0,
        right: 330,
        bottom: 230,
    };
    p.relayout(Layout {
        bounds: compact,
        monitors: vec![Monitor {
            id: "preview".into(),
            work: compact,
            dpi: 192,
        }],
    })?;
    let old = p.frame(0);
    verify!(old.dpi < 192);
    let first = center(old.icon);
    // Land in the empty gap below item 0. This is a snap to an
    // occupied cell, not a file Drop onto the icon itself.
    let dst = Point {
        x: first.x,
        y: old.bounds.bottom + 1,
    };
    verify!(p.window.state.borrow().desktop.hit(dst).is_none());
    p.mouse(WM_LBUTTONDOWN, center(p.frame(1).icon), 1);
    p.mouse(WM_MOUSEMOVE, dst, 1);
    p.mouse(WM_LBUTTONUP, dst, 0);
    verify!(center(p.frame(1).icon) == first && p.selected() == [1]);
    verify!(center(p.frame(0).icon) != first);
    p.window.save_layout()?;
    Ok(())
}

fn dense_reload(p: &Probe) -> AppResult<()> {
    p.relayout(full())?;
    verify!(view(p) == View::default());
    verify!(p.window.state.borrow().desktop.focus() == Some(1));
    verify!(center(p.frame(1).icon) == Point { x: 57, y: 38 });
    verify!(p.frame(0).icon != p.frame(1).icon);
    for id in [2, 3] {
        verify!(
            center(p.frame(id).icon)
                == Point {
                    x: 57,
                    y: 38 + id as i32 * 150
                }
        );
    }
    Ok(())
}

pub(crate) fn run(root: &Path, worker: &str) -> AppResult<()> {
    verify!(isolated() && root.parent() == Some(crate::fixture::target()?.as_path()));
    let _guard = Bound::directory(root)?.lock_directory()?;
    let dir = root.join("items");
    let store = root.join("IconLayer/layouts/preview");
    if worker == WRITE {
        fs::create_dir(&dir).map_err(io)?;
    }
    let _items = Bound::directory(&dir)?.lock_directory()?;
    let mut names = NAMES;
    if worker == WRITE {
        for (id, name) in NAMES.iter().enumerate() {
            let f = create(&dir.join(name), &vec![b'a'; [5, 1, 3, 2][id]])?;
            f.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + [3, 1, 4, 2][id]))
                .map_err(io)?;
        }
    } else {
        if worker == RELOAD {
            fs::rename(dir.join(names[0]), dir.join(RENAMED)).map_err(io)?;
            fs::rename(dir.join(names[2]), root.join("prior.txt")).map_err(io)?;
            create(&dir.join(names[2]), b"replacement")?;
        }
        names[0] = RENAMED;
        names.reverse();
    }
    let items: Vec<_> = names
        .into_iter()
        .map(|name| Item {
            name: name.into(),
            source: dir.join(name).into(),
        })
        .collect();
    let p = Probe {
        window: Window::check_layout(items.clone(), root, None)?,
        dir: root,
    };
    p.window.state.borrow_mut().single_click = false;
    match worker {
        WRITE => {
            write(&p, &dir, &store)?;
            drop(p);
            return partial_scan(root, items);
        }
        RELOAD => {
            case(
                &p,
                "restart",
                "reordered identities, rename, replacement, interrupted write, focus",
                || {
                    positions(&p)?;
                    verify!(
                        fs::read(store.join(".pending-interrupted")).map_err(io)? == b"ILYT\x02"
                    );
                    verify!(fs::read(dir.join(NAMES[2])).map_err(io)? == b"replacement");
                    Ok(())
                },
            )?;
            let earlier = p.window.save_layout()?;
            p.click(0, 0);
            let latest = p.window.save_layout()?;
            verify!(latest == earlier + 1);
            drop(p);
            let file = store.join(if latest.is_multiple_of(2) {
                "layout-b.bin"
            } else {
                "layout-a.bin"
            });
            fs::rename(&file, root.join("latest.original")).map_err(io)?;
            create(&file, b"ILYT\x02")?;
            println!(r#"{{"layout":"damage","previous":{earlier},"damaged":{latest}}}"#);
            return Ok(());
        }
        RECOVER => {
            case(
                &p,
                "recovery",
                "bad slot quarantined; previous verified focus and homes restored",
                || {
                    positions(&p)?;
                    let bad = fs::read_dir(&store)
                        .map_err(io)?
                        .filter_map(Result::ok)
                        .filter(|f| f.file_name().to_string_lossy().contains(".bad-"))
                        .collect::<Vec<_>>();
                    verify!(bad.len() == 1 && fs::read(bad[0].path()).map_err(io)? == b"ILYT\x02");
                    Ok(())
                },
            )?;
            p.show()?;
            case(
                &p,
                "defaults",
                "explicit reset clears custom layout",
                || {
                    menu(&p, Mode::Custom, "restore-defaults", "reset")?;
                    verify!(view(&p) == View::default());
                    Ok(())
                },
            )?;
            case(
                &p,
                "dense-drop",
                "guest displaces primary occupant on a compact 192 DPI source",
                || dense_move(&p),
            )?;
        }
        DENSE => case(
            &p,
            "dense-restart",
            "active relocation outranks the displaced item after restoring topology",
            || dense_reload(&p),
        )?,
        _ => return Err("布局检查阶段无效".into()),
    }
    verify!(
        !root.join("IconLayer/layouts/desktop").exists()
            && !root.join("IconLayer/layouts/shell-preview").exists()
    );
    p.window.check_error()
}
