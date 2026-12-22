use super::*;
use crate::render::LabelStyle;
use crate::settings::{EditorCase, inspect_editor};
use desktop_settings::layout::controls::{DAY, DEFAULT_THEME, NIGHT, ORGANIZE, THEME};
use std::cell::RefCell;
use windows::Win32::{System::Threading::GetCurrentThreadId, UI::Controls::BST_CHECKED};

mod grid;
mod labels;

type EditorProbe = Box<dyn FnOnce(HWND) -> AppResult<()>>;

// Exercise real TrackPopupMenu and the real editor using only owner-thread
// messages on a fresh non-input desktop. No hooks, taskbar icon or user data.
thread_local! {
    static STEP: Cell<u32> = const { Cell::new(0) };
    static TICKS: Cell<u32> = const { Cell::new(0) };
    static TARGET: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static EDITOR: Cell<Option<EditorProbe>> = const { Cell::new(None) };
    static OBSERVED: RefCell<Option<AppResult<()>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn drive(owner: HWND, _: u32, _: usize, _: u32) {
    unsafe {
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let active = GetGUIThreadInfo(GetCurrentThreadId(), &mut gui).is_ok()
            && gui.flags.contains(GUI_INMENUMODE)
            && gui.hwndMenuOwner == owner;
        let dialog = FindWindowW(w!("RustIconLayer.Settings"), None)
            .ok()
            .filter(|&hwnd| {
                GetWindowThreadProcessId(hwnd, None) == GetCurrentThreadId()
                    && GetWindow(hwnd, GW_OWNER).ok() == Some(owner)
            });
        TICKS.set(TICKS.get() + 1);
        if TICKS.get() > 150 {
            if active {
                let _ = EndMenu();
            }
            if let Some(hwnd) = dialog {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }
        if active {
            let (start, key) = match STEP.get() {
                0 | 1 => (0, VK_DOWN),
                6 | 7 => (6, VK_UP),
                _ => return,
            };
            let key = if tray::highlighted(owner, start == 0) {
                STEP.set(start + 2);
                VK_RETURN
            } else {
                STEP.set(start + 1);
                key
            };
            let _ = PostMessageW(Some(owner), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(1));
            return;
        }
        let Some(hwnd) = dialog else { return };
        if IsWindowVisible(hwnd).as_bool()
            && let Some(inspect) = EDITOR.take()
        {
            let result = inspect(hwnd);
            if result.is_err() {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            OBSERVED.replace(Some(result));
            return;
        }
        let click = |id| {
            if let Ok(child) = GetDlgItem(Some(hwnd), id) {
                SendMessageW(child, BM_CLICK, None, None);
            }
        };
        let checked = |id| {
            GetDlgItem(Some(hwnd), id)
                .is_ok_and(|h| SendMessageW(h, BM_GETCHECK, None, None).0 == BST_CHECKED.0 as isize)
        };
        match STEP.get() {
            2 if checked(10) && checked(35) && checked(40) && checked(41) => {
                STEP.set(3);
                // Re-selecting Settings must not create a second editor.
                SendMessageW(TARGET.get(), tray::OPEN_SETTINGS, None, None);
                for id in [THEME, NIGHT, 10, 33, 37, 40, 41, 12, ORGANIZE] {
                    click(id)
                }
                if let Ok(tree) = GetDlgItem(Some(hwnd), 53) {
                    use windows::Win32::UI::Controls::*;
                    let root = SendMessageW(
                        tree,
                        TVM_GETNEXTITEM,
                        Some(WPARAM(TVGN_ROOT as usize)),
                        None,
                    );
                    let change = TVITEMW {
                        mask: TVIF_STATE,
                        hItem: HTREEITEM(root.0),
                        stateMask: TVIS_STATEIMAGEMASK,
                        state: TREE_VIEW_ITEM_STATE_FLAGS(1 << 12),
                        ..Default::default()
                    };
                    SendMessageW(
                        tree,
                        TVM_SETITEMW,
                        None,
                        Some(LPARAM((&raw const change) as isize)),
                    );
                }
                click(IDOK.0);
            }
            4 if checked(DEFAULT_THEME)
                && checked(NIGHT)
                && checked(33)
                && checked(37)
                && !checked(40)
                && !checked(41) =>
            {
                STEP.set(5);
                for id in [THEME, DAY, 10, 31, 36, 40, 41] {
                    click(id)
                }
                let _ = PostMessageW(
                    Some(hwnd),
                    WM_KEYDOWN,
                    WPARAM(VK_ESCAPE.0 as usize),
                    LPARAM(1),
                );
            }
            9 => {
                STEP.set(10);
                SendMessageW(TARGET.get(), WM_CLOSE, None, None);
            }
            _ => {}
        }
    }
}

fn app() -> AppResult<Window> {
    sample_app(Item {
        name: "sample".into(),
        source: std::env::current_exe().unwrap().into_os_string(),
    })
}

fn sample_app(item: Item) -> AppResult<Window> {
    let mut app = Window::new(vec![item], false)?;
    // This test drives an unpublished tray, not an image provider. Retire
    // the preview worker before showing the HWND on the private desktop.
    // Keep the initial row binding: F5 remaps from that row even when this
    // fixture uses stock pixels rather than an asynchronous image worker.
    let mut stock = Images::stock()?;
    stock.replace(vec![app.state.borrow().bind(0)], &[None]);
    let worker = std::mem::replace(&mut app.state.borrow_mut().images, stock);
    drop(worker);
    app.0.tray = Some(tray::Tray::new(app.hwnd, tray::Purpose::Daily)?);
    TARGET.set(app.hwnd);
    Ok(app)
}

#[test]
fn silent_scopes_keep_errors_and_return_cancellation_to_the_popup() -> AppResult<()> {
    use crate::{check, ole::Host as _};
    check::menus::private(|| {
        let app = app()?;
        let pending = || unsafe { GetUpdateRect(app.hwnd, None, false) }.as_bool();
        unsafe { ValidateRect(Some(app.hwnd), None) }
            .ok()
            .map_err(error)?;
        app.perform(Mode::Rescan, || Err("read".into()));
        app.activity
            .quiet(Quiet::Access, || {
                app.perform_action(crate::command::Action::Refresh);
            })
            .unwrap();
        assert_eq!(
            app.last_error.borrow().as_ref().map(HostError::message),
            Some("read")
        );
        assert!(!pending() && !app.state.borrow().rescan_pending());

        let revision = app.state.borrow().revision;
        app.perform(Mode::Menu, || {
            assert!(app.last_error.borrow().is_none());
            let result = app.with_editor(|| {
                assert!(!app.state.can_commit());
                check::send_owned(app.hwnd, WM_CANCELMODE, 0, 0);
                assert_eq!(app.state.borrow().revision, revision);
                Err("cancel".into())
            });
            assert!(app.activity.running(Mode::Menu));
            assert!(app.state.can_commit());
            check::send_owned(app.hwnd, WM_CANCELMODE, 0, 0);
            assert!(app.check_operation(revision).is_err());
            result
        });
        assert!(app.activity.ready() && app.state.borrow().rescan_pending());
        assert_eq!(
            app.last_error.borrow().as_ref().map(HostError::message),
            Some("cancel")
        );
        app.check_error()
    })
}

/// Query exactly one generated object. The existing menu probe admits
/// only our own Settings command, never an extension, file verb or open.
#[test]
#[ignore = "on-machine Everything and 7-Zip; private desktop, no shell commands"]
fn generated_folder_context_editor() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::private(|| unsafe {
        use windows::Win32::UI::HiDpi::*;
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let root = crate::fixture::fresh_dir("settings-menu-context")?;
        let folder = root.join("Fixture");
        std::fs::create_dir(&folder).map_err(|e| e.to_string())?;
        let bound = crate::snapshot::Bound::directory(&folder)?;
        let mut app = sample_app(Item {
            name: "Fixture".into(),
            source: folder.clone().into_os_string(),
        })?;
        app.0.settings = Session::fixture(root.clone());
        app.state.borrow_mut().restore_appearance(&app.settings)?;
        let owner = app.dialog_owner();
        let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
        let point = {
            let state = app.state.borrow();
            let icon = state
                .desktop
                .frames()
                .into_iter()
                .find(|f| f.id == 0 && !f.ghost)
                .ok_or("生成的文件夹没有图标")?
                .icon;
            let x = ((icon.left + icon.right) / 2 - state.canvas.bounds.left) as u16;
            let y = ((icon.top + icon.bottom) / 2 - state.canvas.bounds.top) as u16;
            LPARAM((x as u32 | (y as u32) << 16) as isize)
        };
        for case in [
            EditorCase::Fresh,
            EditorCase::Hide,
            EditorCase::Unknown,
            EditorCase::Restore,
        ] {
            if matches!(case, EditorCase::Unknown) {
                app.0.settings = Session::fixture(root.clone());
            }
            bound.validate()?;
            let _ = SetFocus(Some(app.hwnd));
            TICKS.set(0);
            EDITOR.set(Some(Box::new(move |hwnd| inspect_editor(hwnd, case))));
            assert_ne!(SetTimer(Some(owner), 1, 40, Some(drive)), 0);
            if matches!(case, EditorCase::Fresh | EditorCase::Unknown) {
                SendMessageW(app.hwnd, tray::OPEN_SETTINGS, None, None);
            } else {
                menu::probe::drive(
                    &root,
                    &format!("menu-{case:?}"),
                    Some("settings"),
                    None,
                    || {
                        crate::check::send_owned(app.hwnd, WM_RBUTTONDOWN, 2, point.0);
                        crate::check::send_owned(app.hwnd, WM_RBUTTONUP, 0, point.0);
                        app.check_error()
                    },
                )?;
            }
            KillTimer(Some(owner), 1).map_err(error)?;
            app.check_error()?;
            OBSERVED
                .take()
                .ok_or_else(|| format!("未看到 {case:?} 设置窗口"))??;
            let expected = usize::from(matches!(case, EditorCase::Hide | EditorCase::Unknown));
            let saved = Session::fixture(root.clone()).current();
            assert_eq!(app.settings.current().hidden.len(), expected);
            assert_eq!(saved.hidden.len(), expected);
            if expected != 0 {
                let text = std::fs::read_to_string(root.join("IconLayer/settings.txt"))
                    .map_err(|e| e.to_string())?;
                assert!(!text.contains("Fixture") && !text.to_lowercase().contains("everything"));
            }
            println!("case={case:?} saved_hidden={expected}");
        }
        bound.validate()?;
        assert!(
            folder
                .read_dir()
                .map_err(|e| e.to_string())?
                .next()
                .is_none()
        );
        println!(
            "fixture={} private folder unchanged; shell invocations=0",
            crate::fixture::evidence(&root)
        );
        Ok(())
    })
}

/// Text fixtures only. Open the real editor with a synthetic catalog,
/// then check the popup projection from disk without loading a provider.
#[test]
fn private_editor_group_roundtrip() -> AppResult<()> {
    use crate::settings::{self, MenuEntry, MenuNode, MenuScope};
    settings::private_session(|owner| unsafe {
        let root = if let Some(dir) = std::env::var_os("ICON_LAYER_SETTINGS_CAPTURE") {
            let path = std::path::PathBuf::from(dir).join("store");
            std::fs::create_dir(&path).map_err(|e| e.to_string())?;
            path
        } else {
            crate::fixture::fresh_dir("settings-menu-roundtrip")?
        };
        let scope = MenuScope::Folder;
        let command = |id: u32, label: &str| MenuEntry {
            scope,
            key: format!("k{id:016x}"),
            label: label.into(),
            trail: vec![],
            origin: Default::default(),
        };
        let entries = [
            command(1, "使用火绒安全解除占用"),
            command(2, "使用火绒安全粉碎文件"),
        ];
        let keys = entries.each_ref().map(|e| e.key.clone());
        let mut session = Session::fixture(root.clone());
        println!("source=synthetic_labels provider_queries=0 items=2");
        for case in [
            EditorCase::Collect,
            EditorCase::HideGroup,
            EditorCase::ShowGroup,
        ] {
            TICKS.set(0);
            EDITOR.set(Some(Box::new(move |hwnd| inspect_editor(hwnd, case))));
            assert_ne!(SetTimer(Some(owner), 1, 40, Some(drive)), 0);
            let edited = session.in_menu(|| {
                settings::menu_scope(scope);
                settings::observe_menu(&entries);
                session.edit(owner, &session.current())
            });
            KillTimer(Some(owner), 1).map_err(error)?;
            OBSERVED.take().ok_or("未看到设置窗口")??;
            let prefs = edited?.ok_or("未保存编辑结果")?;
            session.commit(prefs.clone())?;
            session = Session::fixture(root.clone());
            assert_eq!(session.current(), prefs);
            let hidden = matches!(case, EditorCase::HideGroup);
            assert_eq!(prefs.hidden.len(), usize::from(hidden));
            session.in_menu(|| {
                for key in &keys {
                    assert_eq!(settings::hidden(scope, key), hidden);
                    assert!(!settings::hidden(MenuScope::File, key));
                }
                let rows = settings::arrangement(scope, &keys).expect("缺少已保存的菜单布局");
                if hidden {
                    assert!(rows.is_empty());
                } else {
                    let [MenuNode::Folder { name, children, .. }] = rows.as_slice() else {
                        panic!("预期单个文件夹，实际为 {rows:?}");
                    };
                    assert_eq!(name, "火绒");
                    assert_eq!(children, &keys.clone().map(MenuNode::Item));
                }
                println!("case={case:?} reloaded=true projected={rows:?} hidden={hidden}");
            });
        }
        let text = std::fs::read_to_string(root.join("IconLayer/settings.txt"))
            .map_err(|e| e.to_string())?;
        assert!(!text.contains("使用火绒"));
        Ok(())
    })
}

// PostQuitMessage synthesizes WM_QUIT only once posted work is drained.
// Process that work just like the outer pump, without filtering by HWND.
fn pump_until(message: u32) -> AppResult<MSG> {
    let mut msg = MSG::default();
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        unsafe {
            if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            if msg.message == message {
                return Ok(msg);
            }
            if msg.message == WM_QUIT {
                return Err(format!("unexpected quit while waiting for {message:x}"));
            }
            DispatchMessageW(&msg);
        }
    }
    Err(format!(
        "missing message {message:x}; last={:x}, step={}",
        msg.message,
        STEP.get()
    ))
}

#[test]
fn tray_and_menu_apply_cancel_persist_and_exit_in_the_private_editor() -> AppResult<()> {
    crate::check::menus::private(|| unsafe {
        let root = crate::fixture::fresh_dir("settings-tray")?;
        let preview = root.join("preview");
        let folder = preview.join("样本");
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let mut app = sample_app(Item {
            name: "样本".into(),
            source: folder.into_os_string(),
        })?;
        app.0.settings = Session::fixture(root.clone());
        let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(app.hwnd);
        let tray = app.tray.as_ref().unwrap();
        let owner = tray.owner();
        assert_ne!(owner, app.hwnd);
        assert_ne!(SetTimer(Some(owner), 1, 40, Some(drive)), 0);
        tray.test_context();
        assert_eq!(STEP.get(), 2, "tray selection timed out");
        let msg = pump_until(tray::OPEN_SETTINGS)?;
        assert_eq!(msg.hwnd, app.hwnd);
        DispatchMessageW(&msg);
        assert_eq!(
            STEP.get(),
            3,
            "dialog open timed out: {:?}",
            app.last_error.borrow()
        );
        assert!(app.activity.ready());
        assert_eq!(app.settings.current().mode, menu::Mode::Custom);
        let stored = Session::fixture(root.clone()).current();
        assert_eq!(stored.mode, menu::Mode::Custom);
        assert_eq!(stored.mode.design(), Design::Night);
        assert_eq!(
            app.state.borrow().desktop.board.design(),
            stored.mode.design()
        );
        assert_eq!(stored.label_style, LabelStyle::Dark);
        assert_eq!(app.state.borrow().canvas.label_style, stored.label_style);
        let hidden = menu::default_entries()
            .into_iter()
            .find(|entry| entry.scope == crate::settings::MenuScope::Desktop)
            .unwrap();
        assert_eq!(stored.hidden.len(), 1);
        assert!(stored.hidden.contains(&(hidden.scope, hidden.key.clone())));
        app.settings.in_menu(|| {
            assert!(crate::settings::hidden(hidden.scope, &hidden.key));
            assert!(!crate::settings::hidden(
                crate::settings::MenuScope::Folder,
                &hidden.key
            ));
        });
        assert!(!stored.checkboxes && !stored.badges);
        assert_eq!(stored.size, Some(crate::model::IconSize::Large));
        assert_eq!(app.state.borrow().desktop.icon_size(), stored.size);
        assert!(!app.state.borrow().checkboxes);
        STEP.set(4);
        let (dir, rev) = {
            let s = app.state.borrow();
            (s.root(), s.revision)
        };
        app.perform(Mode::Menu, || {
            app.execute(menu::Action::Settings, &dir, rev)
        });
        assert_eq!(STEP.get(), 5);
        assert_eq!(app.settings.current(), stored);
        assert_eq!(
            app.state.borrow().desktop.board.design(),
            stored.mode.design()
        );
        assert_eq!(Session::fixture(root.clone()).current(), stored);
        assert_eq!(app.state.borrow().canvas.label_style, stored.label_style);
        app.arrange(LayoutAction::Undo)?;
        assert_eq!(
            Session::fixture(root.clone()).current().size,
            app.state.borrow().desktop.icon_size()
        );
        app.arrange(LayoutAction::Redo)?;
        assert_eq!(Session::fixture(root.clone()).current().size, stored.size);
        assert_eq!(
            Session::fixture(root.clone()).current().label_style,
            stored.label_style
        );
        std::fs::create_dir(preview.join("第二项")).map_err(|e| e.to_string())?;
        crate::check::send_owned(app.hwnd, WM_KEYDOWN, VK_F5.0 as usize, 1);
        app.check_error()?;
        assert_eq!(app.state.borrow().items().len(), 2);
        assert_eq!(app.state.borrow().canvas.label_style, stored.label_style);
        let mut changed = app.state.borrow().layout.clone();
        changed.bounds.bottom += 1;
        app.resize(changed)?;
        assert_eq!(app.state.borrow().canvas.label_style, stored.label_style);
        assert_eq!(
            app.state.borrow().desktop.board.design(),
            stored.mode.design()
        );
        println!(
            "labels: native -> dark saved, reopened; light cancelled by Esc; dark after undo/redo + F5 (2 items) + canvas rebuild"
        );
        STEP.set(6);
        tray.test_context();
        KillTimer(Some(owner), 1).map_err(error)?;
        assert_eq!(STEP.get(), 8);
        let msg = pump_until(WM_CLOSE)?;
        assert_eq!(msg.hwnd, app.hwnd);
        DispatchMessageW(&msg);
        let msg = pump_until(WM_QUIT)?;
        assert!(app.activity.closed());
        assert_eq!(msg.wParam.0, 0);
        app.check_error()?;
        drop(app);
        assert!(!IsWindow(Some(owner)).as_bool());
        crate::window::outcome(Ok(()))?;
        println!(
            "v4 tray callback -> settings -> save/reopen; per-item hide only in desktop scope; desktop management -> Esc; mode/zoom/undo/redo; exit requested. fixture={}",
            crate::fixture::evidence(&root)
        );
        Ok(())
    })
}

#[test]
fn quit_while_editing_unwinds_to_the_recovery_pump() -> AppResult<()> {
    crate::check::menus::private(|| unsafe {
        let app = app()?;
        let owner = app.dialog_owner();
        STEP.set(9);
        assert_ne!(SetTimer(Some(owner), 1, 40, Some(drive)), 0);
        SendMessageW(app.hwnd, tray::OPEN_SETTINGS, None, None);
        KillTimer(Some(owner), 1).map_err(error)?;
        assert_eq!(STEP.get(), 10);
        assert!(app.activity.closed() && !app.state.borrow().settings_open);
        let quit = pump_until(WM_QUIT)?;
        assert_eq!(quit.wParam.0, 0);
        app.check_error()
    })
}

#[test]
fn settings_write_conflict_keeps_the_render_and_undo_state() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = crate::fixture::fresh_dir("settings-conflict")?;
        let mut app = app()?;
        let preview = app.settings.current();
        assert_eq!(preview.mode, menu::Mode::Native);
        assert_eq!(preview.size, app.state.borrow().desktop.icon_size());
        assert_eq!(preview.mode.design(), Design::Native);
        assert_eq!(
            app.state.borrow().desktop.board.design(),
            preview.mode.design()
        );
        app.0.settings = Session::fixture(root.clone());
        let initial = app.settings.current();
        app.state.borrow_mut().restore_appearance(&app.settings)?;
        assert_eq!(initial.mode.design(), Design::Day);
        app.paint(None)?;
        let pixels = app.state.borrow_mut().canvas.dib.image().data;
        let prior = app.state.borrow().desktop.frames();
        let original_mode = app.settings.current().mode;
        let conflicting = Appearance {
            mode: menu::Mode::Native,
            ..initial.clone()
        };
        Session::fixture(root.clone()).commit(conflicting.clone())?;
        let failed = app.apply_settings(
            &initial,
            Appearance {
                mode: menu::Mode::Custom,
                size: Some(crate::model::IconSize::Large),
                label_style: LabelStyle::Light,
                label_font: crate::text::LabelFont {
                    family: None,
                    points: Some(16),
                },
                show_labels: false,
                badges: false,
                checkboxes: false,
                ..initial.clone()
            },
        );
        assert!(failed.is_err());
        assert_eq!(app.settings.current(), initial);
        assert_eq!(
            app.state.borrow().desktop.board.design(),
            initial.mode.design()
        );
        assert_eq!(app.settings.current().mode, original_mode);
        assert_eq!(app.state.borrow().canvas.label_style, initial.label_style);
        assert_eq!(app.state.borrow().desktop.label_font(), &initial.label_font);
        assert_eq!(
            app.state.borrow().desktop.labels_visible(),
            initial.show_labels
        );
        assert_eq!(app.state.borrow().desktop.frames(), prior);
        assert!(!app.state.borrow().desktop.can_apply(LayoutAction::Undo));
        app.paint(None)?;
        assert!(app.state.borrow_mut().canvas.dib.image().data == pixels);
        assert_eq!(Session::fixture(root).current(), conflicting);
        app.check_error()
    })
}

#[test]
fn private_design_restores_before_install_and_updates_the_existing_shelf() -> AppResult<()> {
    use crate::shelf::{Layout as Shape, Placement, Store, Workspace};
    crate::check::menus::private(|| {
        let root = crate::fixture::fresh_dir("appearance-design")?;
        println!("design_dir={}", root.display());
        let mut app = app()?;
        Session::fixture(root.clone()).commit(Appearance {
            mode: menu::Mode::Custom,
            ..Default::default()
        })?;
        app.0.settings = Session::fixture(root.clone());
        let mut workspace = Workspace::default();
        {
            let mut s = app.state.borrow_mut();
            s.restore_appearance(&app.settings)?;
            assert!(!s.desktop.board.enabled());
            assert_eq!(s.desktop.board.design(), Design::Night);
            let id = workspace.create(
                Shape::Grid,
                "收藏",
                Placement {
                    screen: s.layout.monitors[0].id.clone(),
                    x: 148,
                    y: 60,
                    width: 310,
                    height: 210,
                },
            )?;
            let style = &mut workspace.panel_mut(id).unwrap().style;
            style.accent = 0x7b3291;
            style.radius = 13;
            style.dark = true;
            s.install_test_shelf(&root, workspace.clone(), false)?;
        }
        let revision = app.state.borrow().desktop.board.revision();
        let mut last = None;
        for mode in [menu::Mode::Custom, menu::Mode::Native, menu::Mode::Builtin] {
            let design = mode.design();
            let before = app.settings.current();
            if before.mode != mode {
                app.apply_settings(
                    &before,
                    Appearance {
                        mode,
                        ..before.clone()
                    },
                )?;
            }
            assert_eq!(app.settings.current().mode.design(), design);
            assert_eq!(
                Session::fixture(root.clone()).current().mode.design(),
                design
            );
            app.paint(None)?;
            let mut s = app.state.borrow_mut();
            let board = &s.desktop.board;
            assert_eq!(board.revision(), revision);
            assert_eq!(board.workspace(), &workspace);
            assert_eq!(board.design(), design);
            assert_eq!(board.frames()[0].design, design);
            let image = s.canvas.dib.image();
            image.save(&root.join(format!("{design:?}.png")))?;
            assert!(last.as_ref() != Some(&image.data));
            last = Some(image.data);
            let monitors = s.layout.monitors.clone();
            s.desktop.install_board(workspace.clone(), &monitors, true);
            assert_eq!(s.desktop.board.frames()[0].design, design);
        }
        assert!(Store::isolated(&root)?.record().is_none());
        app.check_error()?;
        drop(app);

        let mut reopened = self::app()?;
        reopened.0.settings = Session::fixture(root);
        reopened
            .state
            .borrow_mut()
            .restore_appearance(&reopened.settings)?;
        assert_eq!(reopened.settings.current().mode.design(), Design::Day);
        assert_eq!(reopened.state.borrow().desktop.board.design(), Design::Day);
        reopened.check_error()
    })
}
