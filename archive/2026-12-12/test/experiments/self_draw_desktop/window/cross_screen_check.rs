//! Two actual layered desktop windows. No user monitor, input or file is touched.
use super::*;
use crate::desktop::{NativeEntry, Pidl};
use crate::window::live_open_check::{IsolatedDesktop, pump};
use windows::Win32::UI::Shell::SHCreateItemFromParsingName;
const WIDTH: i32 = 650;
const HEIGHT: i32 = 480;
#[test]
#[ignore = "two private production desktop layers"]
fn loose_icons_cross_screens_and_escape_keeps_the_source() -> Result<()> {
    cross_screen_check(false)
}

#[test]
#[ignore = "two private production desktop layers"]
fn fast_single_drag_uses_the_release_position_after_crossing_back_and_forth() -> Result<()> {
    cross_screen_check(true)
}

fn cross_screen_check(fast: bool) -> Result<()> {
    let _desk = IsolatedDesktop::enter()?;
    unsafe {
        OleInitialize(None)?;
    }
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() }
        }
    }
    let _ole = Ole;
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!(
            "two-screens-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
    fs::create_dir_all(&out)?;
    let path = out.join("双屏拖动.txt");
    fs::write(&path, b"original")?;
    let mut native = vec![NativeEntry {
        path: path.clone(),
        name: "双屏拖动.txt".into(),
        item: unsafe { SHCreateItemFromParsingName(PCWSTR(shell::wide(&path).as_ptr()), None)? },
        desktop_pidl: Rc::new(Pidl(std::ptr::null_mut())),
        position: Point { x: 70, y: 30 },
        folder: false,
        filesystem: true,
        renamed: None,
    }];
    let second = out.join("另一项.txt");
    fs::write(&second, b"second")?;
    let mut sibling = native[0].clone();
    sibling.path = second.clone();
    sibling.name = "另一项.txt".into();
    sibling.position.y += 145;
    sibling.item =
        unsafe { SHCreateItemFromParsingName(PCWSTR(shell::wide(&second).as_ptr()), None)? };
    native.push(sibling);
    let inventory = Rc::new(RefCell::new(native.clone()));
    let parent = WindowHandle(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("Private parent"),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            WIDTH * 2,
            HEIGHT + 30,
            None,
            None,
            None,
            None,
        )?
    });
    let class = unsafe { Class::register(LAYER, Some(procedure))? };
    let store = out.join("layout.json");
    let make = |i: i32| -> Result<_> {
        let rect = RECT {
            left: i * WIDTH,
            top: 0,
            right: (i + 1) * WIDTH,
            bottom: HEIGHT,
        };
        let area = Area {
            work: rect,
            monitor: rect,
        };
        let live = LiveHost::for_open_check(inventory.clone(), area, true)?
            .with_organizer_identity(i == 0);
        DesktopLayer::create(
            &class,
            parent.0,
            live,
            area,
            if i == 0 { 144 } else { 96 },
            (i == 0).then(|| store.clone()),
        )
    };
    let layers = [make(0)?, make(1)?];

    let file = out.join("screens.json");
    let router = cross_screen::Screens::load(inventory.clone(), file.clone())?;
    for l in &layers {
        router.register(l.window.0, &l.state, l.host.clone(), l.area);
        l.show()?;
    }
    let pos = |i: usize| {
        let m = layers[i].state.model.borrow();
        m.visuals.first().map(|v| Point {
            x: (v.icon.left + v.icon.right) / 2,
            y: (v.icon.top + v.icon.bottom) / 2,
        })
    };
    let original = pos(0).unwrap();
    let send = |i: usize, msg: u32, p: Point| unsafe {
        SendMessageW(
            layers[i].window.0,
            msg,
            Some(WPARAM(if msg == WM_LBUTTONUP { 0 } else { 1 })),
            Some(LPARAM(
                (p.x as u16 as usize | ((p.y as u16 as usize) << 16)) as isize,
            )),
        );
    };
    if fast {
        use organizer::DesktopPlacementMode::{Free, Grid};
        for mode in [Grid, Free] {
            layers[0]
                .state
                .model
                .borrow_mut()
                .commit_organizer(organizer::Command::SetDesktopPlacementMode { mode })?;
            // Hold once throughout each burst. Do not pump paints, or deliver a
            // final mouse-move at the button-up point: Windows can coalesce it.
            for (from, to) in [(0_usize, 1_usize), (1, 1), (1, 0), (0, 0)] {
                let cell = |i: usize| {
                    let m = layers[i].state.model.borrow();
                    let e = m.entries.iter().find(|e| e.path == path)?;
                    m.visuals
                        .iter()
                        .find(|v| v.item.id == e.id)
                        .map(|v| v.item.cell)
                };
                let (pressed, offset, source_dpi) = {
                    let m = layers[from].state.model.borrow();
                    let id = m.entries.iter().find(|e| e.path == path).unwrap().id;
                    let v = m.visuals.iter().find(|v| v.item.id == id).unwrap();
                    (
                        Point {
                            x: v.icon.left + 5,
                            y: v.icon.top + 9,
                        },
                        Point { x: 5, y: 9 },
                        m.profile.dpi,
                    )
                };
                let local = |i: usize, x, y| Point {
                    x: x + (i as i32 - from as i32) * WIDTH,
                    y,
                };
                // Choose an unoccupied interior grid slot, then offset within it
                // so that Free and Grid cannot both pass on a snapped position.
                let (release, expected) = {
                    let m = layers[to].state.model.borrow();
                    let profile = &m.profile;
                    let grid = organization::grid_slots(profile)
                        .filter(|c| c.x > 80 && c.x + 2 * profile.grid.step.x < WIDTH && c.y >= 60)
                        .find(|c| {
                            m.visuals.iter().all(|v| {
                                Visual::icon_rect(*c, profile)
                                    .intersection(v.icon)
                                    .is_none()
                            })
                        })
                        .unwrap();
                    if mode == Grid {
                        (
                            local(
                                to,
                                grid.x + profile.grid.step.x - 2,
                                grid.y + profile.grid.step.y / 2,
                            ),
                            grid,
                        )
                    } else {
                        let wanted = Point {
                            x: grid.x + 9,
                            y: grid.y + 7,
                        };
                        let icon = Visual::icon_rect(wanted, profile);
                        (
                            local(
                                to,
                                icon.left + offset.x * profile.dpi as i32 / source_dpi as i32,
                                icon.top + offset.y * profile.dpi as i32 / source_dpi as i32,
                            ),
                            wanted,
                        )
                    }
                };
                send(from, WM_LBUTTONDOWN, pressed);
                for at in [
                    local(1 - from, 410, 299),
                    local(from, 522, 310),
                    local(1 - from, 394, 185),
                ] {
                    send(from, WM_MOUSEMOVE, at);
                }
                send(from, WM_LBUTTONUP, release);
                assert_eq!(
                    cell(to),
                    Some(expected),
                    "{mode:?}: {from}->{to}, mouse-up {release:?}"
                );
                assert!(
                    layers
                        .iter()
                        .all(|l| l.state.model.borrow().visiting.is_empty())
                );
                let mut rows = native.clone();
                cross_screen::Screens::load(inventory.clone(), file.clone())?
                    .project(&mut rows, &[layers[0].area, layers[1].area]);
                let m = layers[to].state.model.borrow();
                let row = rows.iter().find(|r| r.path == path).unwrap();
                assert_eq!(
                    row.position,
                    Point {
                        x: layers[to].area.work.left + expected.x + m.profile.inset.x,
                        y: layers[to].area.work.top + expected.y,
                    },
                    "saved release"
                );
                drop(m);
                pump();
                let m = layers[to].state.model.borrow();
                let region = Visual::icon_rect(expected, &m.profile);
                assert!(
                    m.render
                        .presented_rgba(region)?
                        .chunks_exact(4)
                        .any(|pixel| pixel[3] > 30)
                );
                if from != to {
                    assert!(cell(from).is_none(), "icon left its source");
                }
                drop(m);
                assert_eq!(unsafe { keys::GetCapture() }, std::ptr::null_mut());
            }
        }
        return Ok(());
    }
    for (from, to, cancel) in [(0, 1, true), (0, 1, false), (1, 0, false)] {
        let at = pos(from).unwrap();
        let drop = Point {
            x: (to as i32 - from as i32) * WIDTH + 285,
            y: 210,
        };
        if !cancel {
            layers[from]
                .state
                .dispatch(layers[from].window.0, Event::Focus(true), None);
            layers[from].state.dispatch(
                layers[from].window.0,
                Event::Key(
                    Key::A,
                    Modifiers {
                        ctrl: true,
                        ..Modifiers::default()
                    },
                ),
                None,
            );
            assert_eq!(layers[from].state.model.borrow().input.selected().len(), 2);
        }
        send(from, WM_LBUTTONDOWN, at);
        send(from, WM_MOUSEMOVE, drop);
        let hwnd = unsafe { WindowFromPoint(screen(layers[from].window.0, drop)) };
        assert_eq!(hwnd, layers[to].window.0, "drop receiver");
        assert_eq!(
            layers[to].state.model.borrow().visiting.len(),
            if cancel { 1 } else { 2 },
            "destination ghost"
        );
        pump();
        let ghost = layers[to].state.model.borrow().visiting[0].rect;
        if !cancel && to == 1 {
            let m = layers[to].state.model.borrow();
            let bounds = m.profile.grid.bounds;
            super::super::live_open_check::write_bitmap(
                &out.join("secondary-hover.bmp"),
                bounds,
                &m.render.presented_icon(bounds),
            )?;
        }
        assert!(
            layers[to]
                .state
                .model
                .borrow()
                .render
                .presented_rgba(ghost)?
                .chunks_exact(4)
                .any(|p| p[3] > 30),
            "ghost reached layered frame"
        );
        if cancel {
            unsafe {
                SendMessageW(
                    layers[from].window.0,
                    WM_KEYDOWN,
                    Some(WPARAM(keys::VK_ESCAPE as usize)),
                    None,
                );
            }
            send(from, WM_LBUTTONUP, drop);
            assert_eq!(pos(0), Some(original));
            assert!(pos(1).is_none() && !file.exists());
        } else {
            send(from, WM_LBUTTONUP, drop);
            assert!(
                pos(from).is_none() && pos(to).is_some(),
                "ownership: from={:?}, to={:?}",
                pos(from),
                pos(to)
            );
            assert!(layers[to].state.model.borrow().input.selected().len() == 2);
            let recovered = cross_screen::Screens::load(inventory.clone(), file.clone())?;
            let mut rows = native.clone();
            recovered.project(&mut rows, &[layers[0].area, layers[1].area]);
            assert!(
                rows.iter()
                    .all(|row| layers[to].area.contains(row.position))
            );
        }
        assert!(layers[to].state.model.borrow().visiting.is_empty());
        assert_eq!(fs::read(&path)?, b"original");
    }
    let final_area = [layers[0].area, layers[1].area];
    let expected = layers[0].state.model.borrow().positions.clone();
    drop(layers);
    *inventory.borrow_mut() = native;
    let restored = cross_screen::Screens::load(inventory.clone(), file)?;
    restored.project(&mut inventory.borrow_mut(), &final_area);
    let reopened = [make(0)?, make(1)?];
    assert_eq!(
        reopened[0]
            .state
            .model
            .borrow()
            .positions
            .values()
            .collect::<BTreeSet<_>>(),
        expected.values().collect::<BTreeSet<_>>()
    );
    assert!(reopened[1].state.model.borrow().visuals.is_empty());
    assert_eq!(fs::read(second)?, b"second");
    Ok(())
}
