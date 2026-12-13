//! An isolated Shell icon view, not the user's desktop or its persisted settings.
use super::*;

#[test]
#[ignore = "hosts an actual Shell view on an inactive desktop"]
fn ctrl_wheel_reads_back_shell_size_and_rebuilds_hit_geometry() {
    std::thread::spawn(|| check().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check() -> Result<()> {
    let _private = IsolatedDesktop::enter()?;
    unsafe {
        OleInitialize(None)?;
    }
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe {
                OleUninitialize();
            }
        }
    }
    let _ole = Ole;
    let dir = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!(
            "wheel-{}",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
    fs::create_dir_all(&dir)?;
    let file = dir.join("zoom.txt");
    fs::write(&file, b"sample")?;
    let probe = Probe::new_in(&[&file], true, Some(dir.join("layout.json")))?;
    probe
        .state
        .bind_transfer_at(probe.hwnd, Some(dir.clone()))?;
    assert!(probe.state.loose_key(
        probe.hwnd,
        0x41,
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
        false
    ));
    let before_selection = probe.state.model.borrow().input.selected().clone();
    assert_eq!(before_selection.len(), 1);
    unsafe {
        let browser: IExplorerBrowser =
            CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)?;
        struct Browser(IExplorerBrowser);
        impl Drop for Browser {
            fn drop(&mut self) {
                unsafe {
                    let _ = self.0.Destroy();
                }
            }
        }
        browser.SetOptions(EBO_NOBORDER | EBO_NOTRAVELLOG | EBO_NOPERSISTVIEWSTATE)?;
        browser.Initialize(
            probe.hwnd,
            &RECT {
                left: 0,
                top: 0,
                right: 400,
                bottom: 300,
            },
            Some(&FOLDERSETTINGS {
                ViewMode: FVM_ICON.0 as u32,
                fFlags: (FWF_DESKTOP | FWF_NOSCROLL | FWF_NOWEBVIEW | FWF_NOBROWSERVIEWSTATE).0
                    as u32,
            }),
        )?;
        let _owner = Browser(browser.clone());
        browser.BrowseToObject(&shell::drag_drop::resolve(&dir)?, 0)?;
        let deadline = Instant::now() + Duration::from_secs(4);
        let view = loop {
            pump();
            if let Ok(v) = browser.GetCurrentView::<IFolderView2>() {
                break v;
            }
            if Instant::now() > deadline {
                return Err("private Shell view did not initialize".into());
            }
        };
        view.SetViewModeAndIconSize(FVM_ICON, 48)?;
        let list = FindWindowExW(
            Some(view.cast::<IShellView>()?.GetWindow()?),
            None,
            w!("SysListView32"),
            None,
        )?;
        let mut pid = 0;
        GetWindowThreadProcessId(list, Some(&mut pid));
        assert_eq!(pid, std::process::id());
        let _ = ShowWindow(list, SW_HIDE);
        let read = || -> Result<i32> {
            let mut mode = FOLDERVIEWMODE::default();
            let mut size = 0;
            view.GetViewModeAndIconSize(&mut mode, &mut size)?;
            Ok(size)
        };
        let initial = read()?;
        shell::background::explorer::forward_zoom(list, WPARAM((120 << 16) | 8), LPARAM(0))?;
        let until = Instant::now() + Duration::from_secs(1);
        while read()? == initial && Instant::now() < until {
            pump();
            std::thread::sleep(Duration::from_millis(8));
        }
        let enlarged = read()?;
        assert!(enlarged > initial, "native wheel: {initial} -> {enlarged}");
        let mut profile = probe.host.profile(probe.state.model.borrow().area, 96)?;
        profile.grid.step.x += enlarged - profile.icon;
        profile.grid.step.y += enlarged - profile.icon;
        profile.icon = enlarged;
        probe.state.apply_zoom_profile(probe.hwnd, profile)?;
        let mut m = probe.state.model.borrow_mut();
        m.paint(probe.hwnd, &*probe.host)?;
        assert_eq!(m.hits[0].image.right - m.hits[0].image.left, enlarged);
        assert_eq!(m.input.selected(), &before_selection);
        let frame = Rect {
            left: 0,
            top: 0,
            right: 320,
            bottom: 200,
        };
        write_bitmap(
            &dir.join("zoomed-selection.bmp"),
            frame,
            &m.render.presented_icon(frame),
        )?;
        println!("private native icon size {initial} -> {enlarged}, selection unchanged");
    }
    Ok(())
}
