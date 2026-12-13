//! Exercises the production settings window and live layers on a private,
//! non-input desktop. Neither Explorer nor any sample target is launched.
use super::*;
use crate::desktop::{NativeEntry, Pidl};
use std::{
    ffi::c_void,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
            Variant::VARIANT,
        },
        UI::{
            Accessibility::{
                AccessibleObjectFromWindow, IAccessible, ROLE_SYSTEM_CHECKBUTTON,
                ROLE_SYSTEM_PUSHBUTTON, ROLE_SYSTEM_RADIOBUTTON,
            },
            Controls::{BST_CHECKED, BST_INDETERMINATE, BST_UNCHECKED},
            HiDpi::AdjustWindowRectExForDpi,
            Shell::{IShellItem, IShellLinkW, SHCreateItemFromParsingName, ShellLink},
        },
    },
    core::Interface,
};
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

struct PrivateDesktop(HDESK, HDESK);
impl PrivateDesktop {
    fn enter(nonce: u128) -> Result<Self> {
        let name: Vec<_> = format!("DesktopOrganizer.BadgeSettings.{nonce}")
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            let previous = GetThreadDesktop(GetCurrentThreadId());
            let rights = DESKTOP_READOBJECTS
                | DESKTOP_WRITEOBJECTS
                | DESKTOP_CREATEWINDOW
                | DESKTOP_CREATEMENU;
            let desktop = CreateDesktopW(
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                rights,
                std::ptr::null(),
            );
            if desktop.is_null() {
                return Err(windows::core::Error::from_thread().into());
            }
            if SetThreadDesktop(desktop) == 0 {
                let error = windows::core::Error::from_thread();
                CloseDesktop(desktop);
                return Err(error.into());
            }
            Ok(Self(desktop, previous))
        }
    }
}
impl Drop for PrivateDesktop {
    fn drop(&mut self) {
        unsafe {
            SetThreadDesktop(self.1);
            CloseDesktop(self.0);
        }
    }
}

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        for name in [
            "settings.json",
            "sample.ico",
            "sample.txt",
            "left.lnk",
            "right.lnk",
        ] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn layer_rows(root: &Path) -> Result<Inventory> {
    let target = root.join("sample.txt");
    let icon = root.join("sample.ico");
    fs::write(&target, "safe settings fixture")?;
    fs::write(&icon, include_bytes!("../assets/organizer.ico"))?;
    let mut rows = Vec::new();
    for (name, x, y) in [
        ("left.lnk", 30, 30),
        ("right.lnk", 470, 30),
        ("sample.txt", 30, 130),
    ] {
        let path = root.join(name);
        unsafe {
            if name.ends_with(".lnk") {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(PCWSTR(shell::wide(&target).as_ptr()))?;
                link.SetIconLocation(PCWSTR(shell::wide(&icon).as_ptr()), 0)?;
                link.cast::<IPersistFile>()?
                    .Save(PCWSTR(shell::wide(&path).as_ptr()), true)?;
            }
            let item: IShellItem =
                SHCreateItemFromParsingName(PCWSTR(shell::wide(&path).as_ptr()), None)?;
            rows.push(NativeEntry {
                path,
                name: name.into(),
                item,
                desktop_pidl: Rc::new(Pidl(std::ptr::null_mut())),
                position: Point { x, y },
                folder: false,
                filesystem: true,
                renamed: None,
            });
        }
    }
    Ok(Rc::new(RefCell::new(rows)))
}

fn system_icons_follow_native_inventory(layer: &DesktopLayer, base: &[NativeEntry]) -> Result<()> {
    // Feed the live projection three Explorer snapshots without changing
    // the signed-in user's actual Desktop Icon Settings.
    let mut rows = base.to_vec();
    for (index, path) in [
        "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", // This PC
        "::{26EE0668-A00A-44D7-9371-BEB064C98683}", // Control Panel
        shell::recycle_bin::PATH,
    ]
    .into_iter()
    .enumerate()
    {
        let path = PathBuf::from(path);
        let item =
            unsafe { SHCreateItemFromParsingName(PCWSTR(shell::wide(&path).as_ptr()), None)? };
        rows.push(NativeEntry {
            name: shell::display_name(&path)?,
            path,
            item,
            folder: true,
            filesystem: false,
            desktop_pidl: Rc::new(Pidl(std::ptr::null_mut())),
            renamed: None,
            position: Point {
                x: 40 + index as i32 * 110,
                y: 210,
            },
        });
    }
    let show = |rows: &[NativeEntry]| -> Result<BTreeMap<PathBuf, usize>> {
        let mut model = layer.state.model.borrow_mut();
        let prepared =
            model.prepare_reload(|edge, ids| layer.host.entries_from(rows, edge, ids))?;
        model.commit_catalogue(prepared);
        model.paint(layer.window.0, &*layer.host)?;
        let bounds = model.profile.grid.bounds;
        let incremental = model.render.presented_rgba(bounds)?;
        model.render.reset();
        model.paint(layer.window.0, &*layer.host)?;
        assert!(
            incremental == model.render.presented_rgba(bounds)?,
            "incremental frame differs from a fresh D2D target"
        );
        Ok(model
            .entries
            .iter()
            .map(|e| (e.path.clone(), e.id))
            .collect())
    };
    let visible = show(&rows)?;
    let hidden = show(base)?;
    assert_eq!(visible.len(), hidden.len() + 3);
    assert!(
        hidden
            .iter()
            .all(|(path, id)| visible.get(path) == Some(id))
    );
    assert!(
        rows[base.len()..]
            .iter()
            .all(|system| !hidden.contains_key(&system.path))
    );
    assert_eq!(show(&rows)?, visible);
    // Exercise empty -> full -> empty in the submitted D2D frames using
    // the actual Windows icon pair, without recycling any personal files.
    use windows::Win32::{Foundation::SIZE, Graphics::Imaging::CLSID_WICImagingFactory};
    let wic = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let path = PathBuf::from(shell::recycle_bin::PATH);
    let id = visible[&path];
    let render_bin = |full| -> Result<_> {
        let edge = layer.state.model.borrow().profile.icon;
        let source = shell::recycle_bin::configured_icon(full, SIZE { cx: edge, cy: edge }, &wic)
            .ok_or("没有对应的系统回收站图标")?;
        layer
            .state
            .refresh_item_paths(layer.window.0, std::slice::from_ref(&path), |_, _| {
                Ok(source.clone())
            });
        let mut model = layer.state.model.borrow_mut();
        model.paint(layer.window.0, &*layer.host)?;
        let visual = model
            .visuals
            .iter()
            .find(|v| v.item.id == id)
            .ok_or("回收站未绘制")?;
        let image = model.entries.iter().find(|e| e.id == id).unwrap();
        assert_eq!(image.icon.bytes, source.bytes);
        Ok((source.bytes, model.render.presented_icon(visual.icon)))
    };
    let empty = render_bin(false)?;
    let full = render_bin(true)?;
    assert_eq!(empty.0 != full.0, empty.1 != full.1);
    assert_eq!(render_bin(false)?, empty);
    Ok(())
}

fn next_command(controller: HWND, expected: u32) -> Result<WPARAM> {
    let mut msg = MSG::default();
    if unsafe { PeekMessageW(&mut msg, Some(controller), expected, expected, PM_REMOVE).as_bool() }
        && msg.message == expected
    {
        Ok(msg.wParam)
    } else {
        Err(format!("controller did not receive command {expected:#x}").into())
    }
}

fn key(settings: &settings::Presenter, hwnd: HWND, message: u32, code: u16) {
    let input = MSG {
        hwnd,
        message,
        wParam: WPARAM(u32::from(code) as usize),
        lParam: LPARAM(if message == WM_KEYUP {
            0xc000_0001u32
        } else {
            1
        } as isize),
        ..Default::default()
    };
    if !settings.route_keys(&input) {
        unsafe { DispatchMessageW(&input) };
    }
}

fn button_assertions(buttons: &[HWND; 3], states: [u32; 3]) -> Result<()> {
    assert_eq!(
        states,
        buttons.map(|hwnd| unsafe { SendMessageW(hwnd, BM_GETCHECK, None, None).0 as u32 })
    );
    for ((&hwnd, name), state) in buttons
        .iter()
        .zip(["图标角标", "快捷方式箭头", "管理员盾牌"])
        .zip(states)
    {
        accessible_button(hwnd, name, ROLE_SYSTEM_CHECKBUTTON, state)?;
    }
    Ok(())
}

fn accessible_button(hwnd: HWND, name: &str, role: u32, state: u32) -> Result<()> {
    unsafe {
        let mut raw: *mut c_void = std::ptr::null_mut();
        AccessibleObjectFromWindow(hwnd, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut raw)?;
        let accessible = IAccessible::from_raw(raw);
        let self_child = VARIANT::from(CHILDID_SELF as i32);
        assert_eq!(accessible.get_accName(&self_child)?.to_string(), name);
        assert_eq!(
            i32::try_from(&accessible.get_accRole(&self_child)?)? as u32,
            role
        );
        let mask = i32::try_from(&accessible.get_accState(&self_child)?)? as u32;
        assert_eq!(
            mask & (STATE_SYSTEM_MIXED | STATE_SYSTEM_CHECKED),
            match state {
                2 => STATE_SYSTEM_MIXED,
                1 => STATE_SYSTEM_CHECKED,
                _ => 0,
            }
        );
        assert_eq!(
            GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_DISABLED.0,
            0,
            "{name} must stay usable"
        );
    }
    Ok(())
}

fn proposed_frame(
    hwnd: HWND,
    width: i32,
    height: i32,
    layout_dpi: u32,
    frame_dpi: u32,
) -> Result<RECT> {
    let scale = |size| size * layout_dpi as i32 / 96;
    let mut rect = RECT {
        right: scale(width),
        bottom: scale(height),
        ..RECT::default()
    };
    unsafe {
        AdjustWindowRectExForDpi(
            &mut rect,
            WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32),
            false,
            WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32),
            frame_dpi,
        )?;
    }
    Ok(RECT {
        left: 10,
        top: 10,
        right: 10 + rect.right - rect.left,
        bottom: 10 + rect.bottom - rect.top,
    })
}

fn screenshot(hwnd: HWND, path: &Path) -> Result<()> {
    unsafe {
        let mut bounds = RECT::default();
        GetWindowRect(hwnd, &mut bounds)?;
        let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let result = bitmap.map(|bitmap| {
            let old = SelectObject(dc, bitmap.into());
            let _ = UpdateWindow(hwnd);
            SendMessageW(
                hwnd,
                WM_PRINT,
                Some(WPARAM(dc.0 as usize)),
                Some(LPARAM(
                    (PRF_CLIENT | PRF_CHILDREN | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
                )),
            );
            let _ = GdiFlush();
            let size = (width * height * 4) as usize;
            let mut bmp = Vec::with_capacity(54 + size);
            bmp.extend(b"BM");
            bmp.extend(((54 + size) as u32).to_le_bytes());
            bmp.extend([0; 4]);
            bmp.extend(54u32.to_le_bytes());
            bmp.extend(40u32.to_le_bytes());
            bmp.extend(width.to_le_bytes());
            bmp.extend((-height).to_le_bytes());
            bmp.extend(1u16.to_le_bytes());
            bmp.extend(32u16.to_le_bytes());
            bmp.extend([0; 24]);
            bmp.extend(std::slice::from_raw_parts(bits.cast::<u8>(), size));
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            bmp
        });
        let _ = DeleteDC(dc);
        fs::write(path, result?)?;
    }
    Ok(())
}

#[test]
#[ignore = "creates real Win32 windows on a private, non-input desktop"]
fn isolated_badge_settings_window_updates_live_layers() -> Result<()> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let _desktop = PrivateDesktop::enter(nonce)?;
    unsafe {
        SetThreadDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
        OleInitialize(None)?;
    }
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _ole = Ole;
    let root = std::env::temp_dir().join(format!("desktop-drawing-badges-{nonce}"));
    fs::create_dir(&root)?;
    let fixture = Fixture(root);
    let store = Store::isolated(fixture.0.join("settings.json"));
    let overrides = Overrides::default();
    let mut choices = store.load(overrides)?;
    assert!(!fixture.0.join("settings.json").exists());
    let rows = layer_rows(&fixture.0)?;
    let parent = WindowHandle(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!(""),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            880,
            320,
            None,
            None,
            None,
            None,
        )?
    });
    let class = unsafe { Class::register(LAYER, Some(procedure))? };
    let layers = [0, 440].map(|left| {
        let work = RECT {
            left,
            top: 0,
            right: left + 440,
            bottom: 320,
        };
        let area = Area {
            work,
            monitor: work,
        };
        let host = LiveHost::for_open_check(rows.clone(), area, true)?;
        DesktopLayer::create(&class, parent.0, host, area, 96, None)
    });
    let [left, right] = layers;
    let layers = [left?, right?];
    for layer in &layers {
        layer.show()?;
    }
    let capture = || {
        layers
            .each_ref()
            .map(|layer| {
                let mut model = layer.state.model.borrow_mut();
                model.paint(layer.window.0, &*layer.host)?;
                Ok::<_, Box<dyn std::error::Error>>(
                    model
                        .visuals
                        .iter()
                        .map(|v| model.render.presented_icon(v.icon))
                        .collect::<Vec<_>>(),
                )
            })
            .into_iter()
            .collect::<Result<Vec<_>>>()
    };
    let original = capture()?;
    let preserved = layers
        .each_ref()
        .map(|l| l.state.model.borrow().positions.clone());
    let icons = tray::AppIcons::new()?;
    let mut settings = settings::Presenter::default();
    let open = |settings: &mut settings::Presenter, choices: Choices| -> Result<HWND> {
        application::dispatch_action(parent.0, tray::TrayAction::OpenSettings);
        next_command(parent.0, settings::OPEN)?;
        settings.show(parent.0, parent.0, &icons, choices.appearance())?;
        Ok(unsafe { FindWindowW(None, w!("桌面绘制设置"))? })
    };
    let hwnd = open(&mut settings, choices)?;
    assert_eq!(open(&mut settings, choices)?, hwnd);
    unsafe {
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
        assert!(IsIconic(hwnd).as_bool());
    }
    assert_eq!(open(&mut settings, choices)?, hwnd);
    assert!(!unsafe { IsIconic(hwnd).as_bool() });
    let mut buttons = [HWND::default(); 3];
    let nav = unsafe { GetNextDlgTabItem(hwnd, None, false)? };
    unsafe {
        let mut current = Some(nav);
        for button in &mut buttons {
            *button = GetNextDlgTabItem(hwnd, current, false)?;
            current = Some(*button);
        }
    }
    let apply = |settings: &settings::Presenter, current: Choices, expected| -> Result<Choices> {
        let control =
            settings::control(next_command(parent.0, settings::CHANGE)?).ok_or("bad choice")?;
        assert_eq!(control, expected);
        let next = choose_badge(&store, current, control, &layers)?;
        settings.sync(next.appearance());
        Ok(next)
    };
    let click = |hwnd| unsafe { SendMessageW(hwnd, BM_CLICK, None, None) };
    let (on, off, mixed) = (BST_CHECKED.0, BST_UNCHECKED.0, BST_INDETERMINATE.0);
    accessible_button(nav, "桌面图标", ROLE_SYSTEM_RADIOBUTTON, on)?;
    click(nav);
    accessible_button(nav, "桌面图标", ROLE_SYSTEM_RADIOBUTTON, on)?;
    assert!(
        next_command(parent.0, settings::CHANGE).is_err(),
        "page selection must not change settings"
    );
    button_assertions(&buttons, [on, on, on])?;
    let system = unsafe { GetNextDlgTabItem(hwnd, Some(buttons[2]), false)? };
    accessible_button(system, "Windows 桌面图标设置…", ROLE_SYSTEM_PUSHBUTTON, 0)?;
    click(system);
    next_command(parent.0, settings::SYSTEM_ICONS)?;
    settings.system_icons_open(true);
    assert!(unsafe { keys::IsWindowEnabled(system.0) } == 0);
    settings.system_icons_open(false);
    click(buttons[1]);
    choices = apply(&settings, choices, Control::Arrow)?;
    button_assertions(&buttons, [mixed, off, on])?;
    let without_arrow = capture()?;
    assert_ne!(
        original[0][0], without_arrow[0][0],
        "first display uploaded a new raster"
    );
    assert_ne!(
        original[1][0], without_arrow[1][0],
        "second display uploaded a new raster"
    );
    assert_eq!(
        original[0][1], without_arrow[0][1],
        "ordinary document was unmodified"
    );
    let artifacts = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("badge-settings-{nonce}"));
    fs::create_dir_all(&artifacts)?;
    screenshot(hwnd, &artifacts.join("mixed.bmp"))?;
    // The new appearance also controls later targeted reads of the same items.
    for layer in &layers {
        let model = layer.state.model.borrow();
        let link = &model.entries[0];
        assert_eq!(
            layer.host.item_icon(&link.path, model.profile.icon)?.bytes,
            link.icon.bytes
        );
    }
    assert_eq!(store.load(overrides)?.appearance(), choices.appearance());
    let blocked = Store::isolated(fixture.0.join("sample.txt").join("settings.json"));
    assert!(choose_badge(&blocked, choices, Control::All, &layers).is_err());
    assert_eq!(capture()?, without_arrow);
    assert_eq!(store.load(overrides)?.appearance(), choices.appearance());
    click(buttons[0]);
    choices = apply(&settings, choices, Control::All)?;
    button_assertions(&buttons, [on, on, on])?;
    assert_eq!(capture()?, original);
    click(buttons[0]);
    choices = apply(&settings, choices, Control::All)?;
    button_assertions(&buttons, [off, off, off])?;
    let off_frame = capture()?;
    assert_eq!(
        off_frame, without_arrow,
        "standard links have no native admin shield"
    );
    unsafe {
        keys::SetActiveWindow(hwnd.0);
        keys::SetFocus(nav.0);
        assert_eq!(keys::GetFocus(), nav.0);
    }
    key(&settings, nav, WM_KEYDOWN, keys::VK_SPACE);
    key(&settings, nav, WM_KEYUP, keys::VK_SPACE);
    accessible_button(nav, "桌面图标", ROLE_SYSTEM_RADIOBUTTON, on)?;
    key(&settings, nav, WM_KEYDOWN, keys::VK_TAB);
    assert_eq!(unsafe { keys::GetFocus() }, buttons[0].0);
    key(&settings, buttons[0], WM_KEYDOWN, keys::VK_TAB);
    assert_eq!(unsafe { keys::GetFocus() }, buttons[1].0);
    key(&settings, buttons[1], WM_KEYDOWN, keys::VK_TAB);
    assert_eq!(unsafe { keys::GetFocus() }, buttons[2].0);
    key(&settings, buttons[2], WM_KEYDOWN, keys::VK_SPACE);
    key(&settings, buttons[2], WM_KEYUP, keys::VK_SPACE);
    choices = apply(&settings, choices, Control::Shield)?;
    button_assertions(&buttons, [mixed, off, on])?;
    assert_eq!(store.load(overrides)?.appearance(), choices.appearance());
    assert_eq!(
        preserved,
        layers
            .each_ref()
            .map(|l| l.state.model.borrow().positions.clone())
    );
    // Synthetic per-monitor DPI message exercises the real layout without
    // modifying system display settings.
    unsafe {
        let actual = GetDpiForWindow(hwnd.0);
        let narrow = proposed_frame(hwnd, 432, 306, actual, actual)?;
        SetWindowPos(
            hwnd,
            None,
            narrow.left,
            narrow.top,
            narrow.right - narrow.left,
            narrow.bottom - narrow.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
        let mut nav_bounds = RECT::default();
        let mut content_bounds = RECT::default();
        GetWindowRect(nav, &mut nav_bounds)?;
        GetWindowRect(buttons[0], &mut content_bounds)?;
        assert!(nav_bounds.right < content_bounds.left);
        screenshot(hwnd, &artifacts.join("mixed-narrow.bmp"))?;
        let alternate = if actual >= 144 { 96 } else { 144 };
        let proposed = proposed_frame(hwnd, 720, 300, alternate, actual)?;
        SendMessageW(
            hwnd,
            WM_DPICHANGED,
            Some(WPARAM(((alternate << 16) | alternate) as usize)),
            Some(LPARAM(std::ptr::from_ref(&proposed) as isize)),
        );
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client)?;
        assert_eq!(
            (client.right, client.bottom),
            (720 * alternate as i32 / 96, 300 * alternate as i32 / 96)
        );
        let mut bounds = RECT::default();
        GetWindowRect(buttons[2], &mut bounds)?;
        assert_eq!(bounds.bottom - bounds.top, 52 * alternate as i32 / 96);
        screenshot(
            hwnd,
            &artifacts.join(format!("mixed-{}pct.bmp", alternate * 100 / 96)),
        )?;
        SendMessageW(hwnd, WM_CLOSE, None, None);
        assert!(!IsWindowVisible(hwnd).as_bool());
        assert!(
            layers
                .iter()
                .all(|layer| IsWindowVisible(layer.window.0).as_bool())
        );
        let mut quit = MSG::default();
        assert!(!PeekMessageW(&mut quit, None, WM_QUIT, WM_QUIT, PM_REMOVE).as_bool());
        assert_eq!(open(&mut settings, store.load(overrides)?)?, hwnd);
        button_assertions(&buttons, [mixed, off, on])?;
        icon_review::check_slow_reader(&layers, &fixture.0.join("left.lnk"))?;
        system_icons_follow_native_inventory(&layers[0], &rows.borrow())?;
        application::dispatch_action(parent.0, tray::TrayAction::RestoreAndExit);
        while PeekMessageW(&mut quit, None, 0, 0, PM_REMOVE).as_bool() && quit.message != WM_QUIT {
            DispatchMessageW(&quit);
        }
        assert_eq!((quit.message, quit.wParam.0), (WM_QUIT, 0));
    }
    println!(
        "Win32 navigation, keyboard, checked/mixed/unchecked, resize and DPI, screen caches, persisted reload, save failure, singleton and restore command; {}",
        artifacts.display()
    );
    Ok(())
}

#[test]
#[ignore = "private desktop; measures real Shell reads for a New-file inventory change"]
fn incremental_new_file_refresh_keeps_existing_icons() -> Result<()> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let _desktop = PrivateDesktop::enter(nonce)?;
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
    let dir = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("new-refresh-{nonce}"));
    fs::create_dir_all(&dir)?;
    let inventory = layer_rows(&dir)?;
    // Keep real local Shell links in the mix: text-only fake rasters hide the
    // cost of reading the shortcut, its high-resolution icon and badge.
    let template = inventory.borrow()[0].clone();
    for i in 0..81 {
        let name = format!("item-{i}.lnk");
        let path = dir.join(&name);
        fs::copy(&template.path, &path)?;
        let item =
            unsafe { SHCreateItemFromParsingName(PCWSTR(shell::wide(&path).as_ptr()), None)? };
        inventory.borrow_mut().push(NativeEntry {
            name,
            path,
            item,
            ..template.clone()
        });
    }
    let bounds = RECT {
        left: 0,
        top: 0,
        right: 800,
        bottom: 600,
    };
    let host = LiveHost::for_open_check(
        inventory.clone(),
        Area {
            monitor: bounds,
            work: bounds,
        },
        true,
    )?
    .with_organizer_identity(true);
    let mut ids = Ids::default();
    let old = host.entries(48, &mut ids)?;
    assert_eq!(old.len(), 84);
    let path = dir.join("New document.txt");
    fs::write(&path, b"new")?;
    let item = unsafe { SHCreateItemFromParsingName(PCWSTR(shell::wide(&path).as_ptr()), None)? };
    inventory.borrow_mut().push(NativeEntry {
        path: path.clone(),
        name: "New document.txt".into(),
        item,
        ..template.clone()
    });
    let dirty = BTreeSet::from([path]);
    let start = Instant::now();
    let full = host.entries(48, &mut ids.clone())?;
    let full_ms = start.elapsed().as_secs_f64() * 1000.;
    let mut retained = Vec::new();
    let start = Instant::now();
    let next = host.reconcile_entries(
        &inventory.borrow(),
        48,
        &mut ids,
        &old,
        &dirty,
        &mut retained,
    )?;
    let incremental_ms = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(retained.len(), 84);
    assert_eq!(next.len(), 85);
    for (a, b) in next.iter().zip(&full) {
        assert_eq!(
            (&a.path, &a.identity, a.id, &a.icon.bytes),
            (&b.path, &b.identity, b.id, &b.icon.bytes)
        );
    }
    // If a surviving icon is explicitly invalidated in the same batch, it
    // must be read before publication, not skipped along with the old rows.
    let dirty = BTreeSet::from([template.path.clone()]);
    retained.clear();
    host.reconcile_entries(
        &inventory.borrow(),
        48,
        &mut ids,
        &next,
        &dirty,
        &mut retained,
    )?;
    assert_eq!(retained.len(), 84);
    assert!(!retained.contains(&template.path));
    println!(
        "84 -> 85 entries: synchronous Shell reads 85 -> 1; full={full_ms:.1}ms incremental={incremental_ms:.1}ms"
    );
    Ok(())
}
#[test]
#[ignore = "read-only timings of current Explorer view; no paths or filenames reported"]
fn live_refresh_phase_costs() -> Result<()> {
    unsafe {
        OleInitialize(None)?;
    }
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _ole = Ole;
    let native = NativeView::connect()?;
    let start = Instant::now();
    let rows = Rc::new(RefCell::new(native.catalogue()?));
    let catalogue = start.elapsed();
    let mut times = vec![];
    for (area, dpi) in Area::all()? {
        let edge = native.profile(area, dpi)?.icon;
        let host = LiveHost::for_open_check(rows.clone(), area, true)?;
        for row in rows
            .borrow()
            .iter()
            .filter(|row| area.contains(row.position))
        {
            let start = Instant::now();
            let _ = host.item_icon(&row.path, edge)?;
            times.push(start.elapsed());
        }
    }
    times.sort();
    println!(
        "live rows={} catalogue={catalogue:?} review_total={:?} review_max={:?} over_16ms={}",
        times.len(),
        times.iter().sum::<Duration>(),
        times.last(),
        times
            .iter()
            .filter(|t| **t > Duration::from_millis(16))
            .count()
    );
    Ok(())
}
