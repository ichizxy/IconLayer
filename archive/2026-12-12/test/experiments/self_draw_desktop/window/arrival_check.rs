//! Real Shell verbs / registered OLE, with a disposable directory and hidden-from-user desktop.
use super::*;
use windows::Win32::{
    Foundation::POINTL,
    System::SystemServices::{MK_CONTROL, MK_LBUTTON, MODIFIERKEYS_FLAGS},
};

#[test]
#[ignore = "creates real Shell items on a private Win32 desktop"]
fn wallpaper_arrivals_use_gesture_pixels_and_survive_reload() -> Result<()> {
    let _desk = IsolatedDesktop::enter()?;
    unsafe { OleInitialize(None)? };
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
            "wallpaper-anchors-{}",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
    let wallpaper = out.join("desktop");
    fs::create_dir_all(&wallpaper)?;
    let old = wallpaper.join("old.txt");
    fs::write(&old, b"existing")?;
    let area_layout = out.join("layout.json");
    let probe = Probe::new_in(&[&old], true, Some(area_layout.clone()))?;
    let area = probe.state.model.borrow().area;
    let inventory = Rc::new(RefCell::new(vec![]));
    let store = out.join("screen-positions.json");
    let router = cross_screen::Screens::load(inventory.clone(), store.clone())?;
    router.register(probe.hwnd, &probe.state, probe.host.clone(), area);
    probe
        .state
        .bind_transfer_at(probe.hwnd, Some(wallpaper.clone()))?;
    let target = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let submit = |src: &Path, at: Point, keys: MODIFIERKEYS_FLAGS| -> Result<()> {
        let data = shell::drag_drop::explorer_file_data_for_test(probe.hwnd, src)?;
        let at = screen(probe.hwnd, at);
        let at = POINTL { x: at.x, y: at.y };
        let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        unsafe {
            target.DragEnter(&data, keys | MK_LBUTTON, at, &mut effect)?;
        }
        assert_ne!(effect, DROPEFFECT_NONE);
        effect = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        unsafe {
            target.Drop(&data, keys, at, &mut effect)?;
        }
        Ok(())
    };
    let set_mode = |mode| {
        probe
            .state
            .model
            .borrow_mut()
            .commit_organizer(organizer::Command::SetDesktopPlacementMode { mode })
    };
    set_mode(organizer::DesktopPlacementMode::Free)?;
    let copy = out.join("copy.txt");
    fs::write(&copy, b"copy me")?;
    let free = Point { x: 273, y: 172 };
    submit(&copy, free, MK_CONTROL)?;
    let set_grid = Point { x: 481, y: 317 };
    set_mode(organizer::DesktopPlacementMode::Grid)?;
    let moved = out.join("move.txt");
    fs::write(&moved, b"move me")?;
    submit(&moved, set_grid, MODIFIERKEYS_FLAGS(0))?;
    let linked_at = Point { x: 155, y: 291 };
    submit(
        &copy,
        linked_at,
        MK_CONTROL | windows::Win32::System::SystemServices::MK_SHIFT,
    )?;
    // A single Explorer-format multi-selection; enable the Shell async
    // protocol and pump this STA until the native worker has finished.
    let batch: Vec<_> = ["batch-a.txt", "batch-b.txt"]
        .into_iter()
        .map(|n| out.join(n))
        .collect();
    for p in &batch {
        fs::write(p, b"batch")?;
    }
    let object = shell::drag_drop::explorer_selection_data_for_test(probe.hwnd, &batch)?;
    let asynchronous = object.cast::<IDataObjectAsyncCapability>()?;
    unsafe {
        asynchronous.SetAsyncMode(true)?;
    }
    let batch_at = Point { x: 279, y: 390 };
    let at = screen(probe.hwnd, batch_at);
    let at = POINTL { x: at.x, y: at.y };
    let mut effect = DROPEFFECT_COPY;
    unsafe {
        target.DragEnter(&object, MK_CONTROL | MK_LBUTTON, at, &mut effect)?;
        assert_eq!(effect, DROPEFFECT_COPY);
        target.Drop(&object, MK_CONTROL, at, &mut effect)?;
    }
    let deadline = Instant::now() + Duration::from_secs(6);
    while unsafe { asynchronous.InOperation()? }.as_bool() && Instant::now() < deadline {
        pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!unsafe { asynchronous.InOperation()? }.as_bool());
    for p in &batch {
        assert!(wallpaper.join(p.file_name().unwrap()).exists());
    }
    while (!wallpaper.join("move.txt").exists() || !wallpaper.join("copy.txt").exists())
        && Instant::now() < deadline
    {
        pump();
    }
    assert!(copy.exists() && !moved.exists());
    // Real Explorer can leave InOperation true even after the filesystem
    // move is visible. The source receipt must not gate presentation.
    let delayed = [
        ("late.txt", Point { x: 700, y: 432 }),
        ("late-peer.txt", Point { x: 766, y: 92 }),
    ];
    let mut awaiting = Vec::new();
    for (name, at) in delayed {
        let source = out.join(name);
        fs::write(&source, b"delayed move")?;
        let site = probe.state.arrival_site(screen(probe.hwnd, at)).unwrap();
        let obj = shell::drag_drop::explorer_file_data_for_test(probe.hwnd, &source)?;
        let cap = obj.cast::<IDataObjectAsyncCapability>()?;
        unsafe {
            cap.SetAsyncMode(true)?;
            cap.StartOperation(None)?;
        }
        let done = site
            .drop_files(
                &wallpaper,
                vec![shell::drag_drop::ShellItem {
                    item: shell::drag_drop::resolve(&source)?,
                    path: source.clone(),
                    filesystem: true,
                }],
            )
            .unwrap();
        let receipt = shell::drag_drop::DropReceipt::async_move_for_test(obj);
        assert!(receipt.pending());
        done(receipt);
        awaiting.push((source, wallpaper.join(name), cap));
    }
    // The native multi-selection may still have positions to publish. The
    // first pass also sees the two additional receipts with no file present.
    let _ = router.settle_arrivals(|| None)?;
    for (source, target, cap) in awaiting {
        fs::rename(&source, &target)?;
        assert!(router.settle_arrivals(|| None)?);
        assert!(unsafe { cap.InOperation()? }.as_bool());
        unsafe {
            cap.EndOperation(windows::Win32::Foundation::S_OK, None, DROPEFFECT_MOVE.0)?;
        }
    }
    // The menu selection is injected; the Shell menu itself runs on Explorer's
    // desktop, which this private desktop intentionally does not control.
    let menu_at = Point { x: 674, y: 135 };
    let unrelated = wallpaper.join("background-sync.txt");
    let new = wallpaper.join("created.txt");
    probe
        .state
        .watch_creation(screen(probe.hwnd, menu_at))
        .unwrap()
        .menu_sent(9);
    fs::write(&unrelated, b"other writer")?;
    fs::write(&new, b"template")?;
    router.menu_returned(9);
    assert!(router.settle_arrivals(|| Some(new.clone()))?);
    let dismiss = wallpaper.join("after-dismiss.txt");
    probe
        .state
        .watch_creation(screen(probe.hwnd, free))
        .unwrap()
        .menu_sent(10);
    fs::write(&dismiss, b"other writer")?;
    router.menu_returned(10);
    assert!(!router.settle_arrivals(|| Some(old.clone()))?);
    // Exercise the real native NewFolder command and its before/after binding.
    probe.state.model.borrow_mut().pointer = Some(Point { x: 590, y: 425 });
    probe
        .state
        .shell_shortcut(probe.hwnd, loose::Shortcut::NewFolder, &[], false)?;
    assert!(
        router.settle_arrivals(|| None)?,
        "NewFolder has an identified directory"
    );

    let native = Point { x: 32, y: 30 };
    let mut rows = vec![];
    for e in fs::read_dir(&wallpaper)? {
        let path = e?.path();
        rows.push(NativeEntry {
            folder: path.is_dir(),
            filesystem: true,
            renamed: None,
            item: shell::drag_drop::resolve(&path)?,
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
            desktop_pidl: Rc::new(Pidl(std::ptr::null_mut())),
            position: native,
        });
    }
    let restored = cross_screen::Screens::load(inventory, store)?;
    restored.project(&mut rows, &[area]);
    let cell = |path: &Path| {
        let r = rows.iter().find(|r| r.path == path).unwrap();
        let p = &probe.state.model.borrow().profile;
        Point {
            x: r.position.x - area.work.left - p.inset.x,
            y: r.position.y - area.work.top,
        }
    };
    {
        let m = probe.state.model.borrow();
        let icon = Visual::icon_rect(cell(&wallpaper.join("copy.txt")), &m.profile);
        assert_eq!(
            (
                icon.left + m.profile.icon / 2,
                icon.top + m.profile.icon / 2
            ),
            (free.x, free.y)
        );
        for (path, pt) in [
            (wallpaper.join("move.txt"), set_grid),
            (new.clone(), menu_at),
            (wallpaper.join(delayed[0].0), delayed[0].1),
            (wallpaper.join(delayed[1].0), delayed[1].1),
            (
                rows.iter()
                    .find(|r| {
                        r.path
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                    })
                    .unwrap()
                    .path
                    .clone(),
                linked_at,
            ),
        ] {
            let c = cell(&path);
            let step = m.profile.grid.step;
            assert!(organization::grid_slots(&m.profile).any(|s| s == c));
            assert!((c.x..c.x + step.x).contains(&pt.x) && (c.y..c.y + step.y).contains(&pt.y));
        }
        for path in [&old, &unrelated, &dismiss] {
            assert_eq!(
                rows.iter().find(|r| &r.path == path).unwrap().position,
                native
            );
        }
        let group: Vec<_> = batch
            .iter()
            .map(|p| cell(&wallpaper.join(p.file_name().unwrap())))
            .collect();
        assert_ne!(group[0], group[1]);
        let step = m.profile.grid.step;
        assert!(
            (group[0].x..group[0].x + step.x).contains(&batch_at.x)
                && (group[0].y..group[0].y + step.y).contains(&batch_at.y)
        );
        assert!(
            (group[0].x - group[1].x).abs() <= step.x && (group[0].y - group[1].y).abs() <= step.y
        );
        assert_ne!(rows.iter().find(|r| r.folder).unwrap().position, native);
        let mut prepared =
            m.prepare_reload(|size, ids| probe.host.entries_from(&rows, size, ids))?;
        let revision = prepared.organizer.as_ref().unwrap().revision();
        router.apply_arrival_pixels(&m, &mut prepared)?;
        assert_eq!(prepared.organizer.as_ref().unwrap().revision(), revision);
        let id = prepared.entries.iter().find(|e| e.path == new).unwrap().id;
        let icon = prepared
            .projection
            .visuals
            .iter()
            .find(|v| v.item.id == id)
            .unwrap()
            .icon;
        assert_eq!(icon, Visual::icon_rect(cell(&new), &m.profile));
        m.persist_reload(&prepared)?;
        drop(m);
        let mut m = probe.state.model.borrow_mut();
        m.commit_catalogue(prepared);
        m.paint(probe.hwnd, &*probe.host)?;
        let displayed = m
            .shell_item_hit(free)
            .expect("painted copy at mouse release");
        assert_eq!(displayed.path, wallpaper.join("copy.txt"));
        let bounds = m.profile.grid.bounds;
        write_bitmap(
            &out.join("landings.bmp"),
            bounds,
            &m.render.presented_icon(bounds),
        )?;
    }
    Ok(())
}
