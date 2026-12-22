//! Real surface command, editor controls and canvas on a private desktop.
//! The native picker is replaced by a generated PNG. Only stock resources
//! are used for the original folder; no Shell extensions or global input.
use super::*;
use crate::{
    model::Rect,
    pixels::Image,
    screens::Monitor,
    settings::{Design, theme},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use windows::Win32::System::Threading::GetCurrentThreadId;

enum Step {
    Apply(PathBuf),
    Cancel(Design),
    Restore,
    Clean(bool),
    Full(PathBuf, bool),
    Save(Option<bool>),
    Answer(bool),
}

thread_local! {
    static PLAN: Cell<Option<Step>> = const { Cell::new(None) };
    static TICKS: Cell<u32> = const { Cell::new(0) };
    static RESULT: Cell<Option<AppResult<()>>> = const { Cell::new(None) };
}

unsafe extern "system" fn drive(owner: HWND, _: u32, _: usize, _: u32) {
    unsafe {
        TICKS.set(TICKS.get() + 1);
        if TICKS.get() > 150 {
            PostQuitMessage(1);
            return;
        }
        let Ok(dialog) = FindWindowW(w!("RustIconLayer.IconEditor"), None) else {
            return;
        };
        if GetWindowThreadProcessId(dialog, None) != GetCurrentThreadId()
            || GetWindow(dialog, GW_OWNER).ok() != Some(owner)
        {
            return;
        }
        let Some(step) = PLAN.take() else { return };
        let mut retry = false;
        let result = (|| -> AppResult<()> {
            let click = |id| -> AppResult<()> {
                let button = GetDlgItem(Some(dialog), id).map_err(error)?;
                if !IsWindowEnabled(button).as_bool() || !IsWindowVisible(button).as_bool() {
                    return Err(format!("图标编辑器按钮 {id} 不可用"));
                }
                SendMessageW(button, BM_CLICK, None, None);
                Ok(())
            };
            let mut select = |path, confirm| {
                crate::icon::editor::choose_fixture(dialog, path)?;
                click(10)?;
                PLAN.set(Some(Step::Save(confirm)));
                retry = true;
                Ok(())
            };
            match step {
                Step::Clean(confirm) => {
                    click(15)?;
                    if confirm {
                        click(16)
                    } else {
                        click(IDCANCEL.0)?;
                        click(IDCANCEL.0)
                    }
                }
                Step::Full(path, confirm) => select(path, Some(confirm)),
                Step::Apply(path) => select(path, None),
                Step::Save(confirm) => {
                    let save = GetDlgItem(Some(dialog), IDOK.0).map_err(error)?;
                    if !IsWindowEnabled(save).as_bool() {
                        PLAN.set(Some(Step::Save(confirm)));
                        retry = true;
                        return Ok(());
                    }
                    SendMessageW(dialog, WM_MOUSEWHEEL, Some(WPARAM(120 << 16)), None);
                    if let Some(confirm) = confirm {
                        PLAN.set(Some(Step::Answer(confirm)));
                        retry = true;
                    }
                    click(IDOK.0)
                }
                Step::Answer(confirm) => {
                    let mut buf = [0u16; 128];
                    let notice = GetDlgItem(Some(dialog), 17).map_err(error)?;
                    let n = GetWindowTextW(notice, &mut buf);
                    let message = String::from_utf16_lossy(&buf[..n as usize]);
                    if !message.contains("已满")
                        || !message.contains("8192")
                        || !IsWindowVisible(notice).as_bool()
                    {
                        return Err("没有进入满额清理确认".into());
                    }
                    if confirm {
                        click(16)
                    } else {
                        click(IDCANCEL.0)?;
                        click(IDCANCEL.0)
                    }
                }
                Step::Cancel(design) => {
                    let mut image = crate::pixels::Dib::new(4, 4)?;
                    SendMessageW(dialog, WM_PRINTCLIENT, Some(WPARAM(image.dc.0 as _)), None);
                    let contrast = theme::high_contrast() || GetSysColor(COLOR_WINDOW) != 0xffffff;
                    let expected = theme::Palette::styled(design, false, contrast);
                    if image.pixels()[0] & 0xffffff != expected.paper {
                        return Err(format!("图标编辑器未采用 {design:?}"));
                    }
                    click(IDCANCEL.0)
                }
                Step::Restore => {
                    click(14)?;
                    click(IDOK.0)
                }
            }
        })();
        if retry && result.is_ok() {
            return;
        }
        RESULT.set(Some(result));
        let _ = PostMessageW(Some(dialog), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

#[test]
fn custom_icon_cleanup_cancel_confirm_and_retry_at_limit() -> AppResult<()> {
    crate::check::menus::private(|| {
        for count in [1, 8192] {
            let root = crate::fixture::fresh_dir("icon-history")?;
            println!("history {count}: {}", crate::fixture::evidence(&root));
            let dir = root.join("desktop");
            let folder = dir.join("旅行相册");
            fs::create_dir_all(&folder).unwrap();
            let old = dir.join("old");
            fs::write(&old, b"fixture").unwrap();
            crate::icon::fill_fixture(&root, &Bound::directory(&dir)?.child(&old)?, count)?;
            let moved = root.join("away");
            fs::rename(old, &moved).unwrap();
            let source = root.join("isolated-source.png");
            art(&source)?;
            let saved = root.join("IconLayer/icons.bin");
            let original = fs::read(&saved).unwrap();
            let app = open(&root, &folder)?;
            let before = capture(&app, &root, "before")?;
            let command = |yes| {
                if count == 1 {
                    Step::Clean(yes)
                } else {
                    Step::Full(source.clone(), yes)
                }
            };
            invoke(&app, command(false))?;
            assert!(fs::read(&saved).unwrap() == original);
            assert!(before == capture(&app, &root, "cancelled")?);
            invoke(&app, command(true))?;
            assert!(fs::metadata(&saved).unwrap().len() < original.len() as u64);
            assert!(app.state.borrow().images.icon_cleanup().is_none());
            let after = capture(&app, &root, "applied")?;
            assert_eq!(before == after, count == 1);
            drop(app);
            let app = open(&root, &folder)?;
            assert!(capture(&app, &root, "restart")? == after);
            assert!(app.state.borrow().images.icon_cleanup().is_none());
            if count == 1 {
                invoke(&app, Step::Apply(source))?;
                assert!(capture(&app, &root, "next")? != before);
            } else {
                invoke(&app, Step::Restore)?;
                assert!(capture(&app, &root, "restored")? == before);
            }
            assert_eq!(fs::read(&moved).unwrap(), b"fixture");
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        }
        Ok(())
    })
}

fn invoke(app: &Window, step: Step) -> AppResult<()> {
    PLAN.set(Some(step));
    TICKS.set(0);
    RESULT.set(None);
    let owner = app.dialog_owner();
    let timer = unsafe { SetTimer(Some(owner), 76, 35, Some(drive)) };
    if timer == 0 {
        return Err("无法启动编辑器检查".into());
    }
    let (dir, revision) = {
        let s = app.state.borrow();
        (s.root(), s.revision)
    };
    app.perform(Mode::Menu, || {
        app.execute(menu::Action::CustomizeIcon, &dir, revision)
    });
    unsafe { KillTimer(Some(owner), timer) }.map_err(error)?;
    if let Some(err) = app.last_error.take() {
        return Err(err.into());
    }
    assert!(app.activity.ready());
    assert!(!app.state.borrow().settings_open);
    RESULT.take().ok_or("没有进入图标编辑器")?
}

fn open(root: &Path, path: &Path) -> AppResult<Window> {
    let app = Window::new(
        vec![Item {
            name: "旅行相册".into(),
            source: path.into(),
        }],
        false,
    )?;
    let mut images = Images::stock()?;
    images.replace(vec![app.state.borrow().bind(0)], &[None]);
    images.use_custom_icons(Ok(root.to_owned()));
    let old = std::mem::replace(&mut app.state.borrow_mut().images, images);
    drop(old);
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 340,
        bottom: 218,
    };
    app.resize(Layout {
        bounds,
        monitors: vec![Monitor {
            id: "icon-test".into(),
            dpi: 144,
            work: bounds,
        }],
    })?;
    app.state.borrow_mut().desktop.select_item(0);
    Ok(app)
}

fn capture(app: &Window, root: &Path, name: &str) -> AppResult<Vec<u32>> {
    let mut state = app.state.borrow_mut();
    let State {
        canvas,
        desktop,
        images,
        ..
    } = &mut *state;
    let frame = desktop.icon_frame(0);
    assert_eq!(frame.image_size, 72);
    images.settle_fixture(0, frame.image_size)?;
    canvas.draw(desktop, images, true)?;
    let image = canvas.dib.image();
    image.save(&root.join(format!("{name}.png")))?;
    Ok(image.data)
}

fn art(path: &Path) -> AppResult<()> {
    let mut data = vec![];
    for y in 0..256i32 {
        for x in -192..192i32 {
            data.push(if y > 180 - (x + 25).abs() / 3 {
                0xff162d4b
            } else if y > 86 + (x - 59).abs() {
                0xff297785
            } else if y > 112 + (x + 80).abs() / 2 {
                0xff20a7b4
            } else if (x + 12).pow(2) + (y - 92).pow(2) < 47 * 47 {
                0xfffff4c2
            } else {
                0xffff7a50 + (y as u32 / 2) * 0x0100
            });
        }
    }
    Image {
        w: 384,
        h: 256,
        data,
    }
    .save(path)
}

#[test]
fn archive_native_surface_roundtrip_and_conflict() -> AppResult<()> {
    use crate::window::archives::Host;
    use crate::{
        model::NativeLayout,
        settings::Archives,
        shelf::{Store, Workspace, placement},
    };
    crate::check::menus::private(|| {
        let root = crate::fixture::fresh_dir("archive-host")?;
        let mut items = vec![];
        for name in ["旅行相册", "书签", "草稿"] {
            let path = root.join("desktop").join(name);
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            items.push(Item {
                name: name.into(),
                source: path.into(),
            });
        }
        let mut app = Window::new(items, false)?;
        app.0.settings = Session::fixture(root.clone());
        let layout = Rect {
            left: 0,
            top: 0,
            right: 1600,
            bottom: 960,
        };
        {
            let mut s = app.state.borrow_mut();
            let mut images = Images::stock()?;
            images.replace((0..3).map(|i| s.bind(i)).collect(), &[None; 3]);
            images.use_custom_icons(Ok(root.clone()));
            s.images = images;
            s.desktop = Desktop::listed_native(
                s.desktop.layout_items().to_vec(),
                NativeLayout {
                    points: vec![
                        Some(Point { x: 333, y: 215 }),
                        Some(Point { x: 120, y: 72 }),
                        Some(Point { x: 122, y: 198 }),
                    ],
                    icon: 72,
                    step: Point { x: 132, y: 126 },
                    grid: false,
                    auto: false,
                },
            )?;
            s.resize(Layout {
                bounds: layout,
                monitors: vec![Monitor {
                    id: "archive".into(),
                    dpi: 144,
                    work: layout,
                }],
            })?;
            s.desktop.select_item(0);
        }
        let source = root.join("fixture.png");
        art(&source)?;
        invoke(&app, Step::Apply(source))?;
        let mut style = app.settings.current();
        style.icons.global.radius = 17;
        style.grid_spacing = Some((97, 112));
        app.apply_settings(&app.settings.current(), style.clone())?;
        let (workspace, icon) = {
            let mut s = app.state.borrow_mut();
            let mut ws = placement::first_run(&s.desktop, &s.layout.monitors)?;
            let panel = ws.panels[0].id;
            let tab = ws.add_tab(panel, "归档")?;
            ws.move_items(s.desktop.layout_items(), &[2, 1], Some(tab), 0)?;
            ws.panel_mut(panel).unwrap().locked = true;
            s.install_test_shelf(&root, ws.clone(), false)?;
            (ws, s.desktop.icon_frame(0).icon)
        };
        let host = Host::fixture(&app, &root);
        let expected = capture(&app, &root, "saved")?;
        host.save()?;
        let entry = host.list()?.remove(0);
        assert_eq!((entry.icons, entry.custom, entry.panels), (3, 1, 2));
        assert_eq!(entry.display.as_ref().unwrap().loose, 1);
        invoke(&app, Step::Restore)?;
        let artwork_path = root.join("IconLayer/icons.bin");
        let empty_artwork = fs::read(&artwork_path).unwrap();
        app.apply_settings(
            &style,
            Appearance {
                size: Some(crate::model::IconSize::Small),
                ..Appearance::default()
            },
        )?;
        app.state
            .borrow_mut()
            .desktop
            .set_workspace(Workspace::default());
        assert_ne!(app.state.borrow().desktop.icon_frame(0).icon, icon);
        assert!(host.load("invalid").is_err());
        assert_eq!(host.list()?.len(), 1);
        Host::fixture(&app, &root).load(&entry.id)?;
        {
            let s = app.state.borrow();
            assert_eq!(s.desktop.icon_frame(0).icon, icon);
            assert_eq!(s.desktop.icon_size(), None);
            assert_eq!(s.desktop.grid_spacing(), style.grid_spacing);
            assert_eq!(s.desktop.board.workspace(), &workspace);
            assert_eq!(s.desktop.board.owner(1), s.desktop.board.owner(2));
            assert!(s.desktop.board.owner(1).is_some());
        }
        assert_eq!(app.settings.current().icons, style.icons);
        app.state.borrow_mut().desktop.select_item(0);
        assert_eq!(capture(&app, &root, "restored")?, expected);
        let backup = host
            .list()?
            .into_iter()
            .find(|e| e.kind == crate::settings::ArchiveKind::Recovery)
            .unwrap();
        assert_eq!((backup.custom, backup.panels), (0, 0));
        assert_eq!(backup.display.as_ref().unwrap().loose, 3);
        // Switching displays can change the live order A without touching
        // shelf.bin B. Failure after loading B (no write) or C (real write)
        // must preserve both A and B, as well as the existing recovery ID.
        let disk = Store::isolated(&root)?.record().unwrap().clone();
        let mut switched = disk.clone();
        {
            let mut s = app.state.borrow_mut();
            let tab = s.desktop.board.owner(1).unwrap();
            switched.move_items(s.desktop.layout_items(), &[1, 2], Some(tab), 0)?;
            assert!(!switched.same_record(&disk));
            s.desktop.set_workspace(switched.clone());
        }
        // A concurrent artwork update fails *after* shelf and settings writes.
        // Both the live state and the persisted preferences must roll back.
        fs::write(&artwork_path, &empty_artwork).unwrap();
        for id in [&entry.id, &backup.id] {
            assert!(Host::fixture(&app, &root).load(id).is_err());
            assert_eq!(host.list()?.len(), 2);
            assert_eq!(host.list()?[0].id, backup.id);
            assert!(Store::isolated(&root)?.record().unwrap().same_record(&disk));
            assert!(
                app.state
                    .borrow()
                    .desktop
                    .board
                    .workspace()
                    .same_record(&switched)
            );
        }
        app.state.borrow_mut().desktop.set_workspace(disk);
        assert_eq!(app.settings.current().icons, style.icons);
        let stored = Session::fixture(root.clone()).current();
        assert_eq!(stored.icons, style.icons);
        assert_eq!(stored.size, None);
        assert_eq!(stored.grid_spacing, style.grid_spacing);
        assert!(fs::read(&artwork_path).unwrap() == empty_artwork);
        let mut concurrent = workspace.clone();
        concurrent.panels[0].locked = !concurrent.panels[0].locked;
        Store::isolated(&root)?.save(&concurrent)?;
        assert!(Host::fixture(&app, &root).load(&backup.id).is_err());
        assert_eq!(host.list()?[0].id, backup.id);
        assert_eq!(Store::isolated(&root)?.record(), Some(&concurrent));
        assert_eq!(capture(&app, &root, "conflict")?, expected);
        Ok(())
    })
}

#[test]
fn custom_icon_editor_surface_roundtrip_at_144dpi() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = crate::fixture::fresh_dir("icon-roundtrip")?;
        println!("evidence: {}", crate::fixture::evidence(&root));
        let folder = root.join("desktop/旅行相册");
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let source = root.join("isolated-source.png");
        art(&source)?;
        let app = open(&root, &folder)?;
        let original = capture(&app, &root, "before")?;
        for mode in desktop_settings::Mode::ALL {
            let before = app.settings.current();
            app.apply_settings(
                &before,
                Appearance {
                    mode,
                    ..before.clone()
                },
            )?;
            invoke(&app, Step::Cancel(mode.design()))?;
        }
        assert!(!root.join("IconLayer/icons.bin").exists());
        invoke(&app, Step::Apply(source.clone()))?;
        let custom = capture(&app, &root, "applied")?;
        assert_ne!(original, custom);
        app.rescan(true)?;
        assert_eq!(custom, capture(&app, &root, "refreshed")?);
        {
            let mut s = app.state.borrow_mut();
            let State {
                canvas,
                images,
                desktop,
                ..
            } = &mut *s;
            let expected = images.preview_icon(0)?.1.ok_or("缺少自定义图标")?;
            for px in [48, 96] {
                images.settle_fixture(0, px)?;
                assert_eq!(
                    images.peek(0, px).data,
                    crate::icon::codec::crop(&expected, 0, 0, expected.w, px)?.data
                );
            }
            let p = Point { x: 56, y: 37 };
            desktop.down(p, Mods::default());
            desktop.move_to(Point { x: 211, y: 103 });
            assert!(desktop.dragging());
            canvas.draw(desktop, images, true)?;
            canvas.dib.image().save(&root.join("drag.png"))?;
            desktop.cancel();
        }
        let bytes = fs::read(root.join("IconLayer/icons.bin")).map_err(|e| e.to_string())?;
        assert!(!bytes.windows(19).any(|w| w == b"isolated-source.png"));
        drop(app);
        fs::rename(&source, root.join("source-unavailable")).map_err(|e| e.to_string())?;
        let renamed = folder.with_file_name("renamed");
        fs::rename(&folder, &renamed).map_err(|e| e.to_string())?;
        let app = open(&root, &renamed)?;
        assert_eq!(custom, capture(&app, &root, "restarted")?);
        invoke(&app, Step::Restore)?;
        assert_eq!(original, capture(&app, &root, "restored")?);
        assert!(fs::read_dir(&renamed).unwrap().next().is_none());
        Ok(())
    })
}
