use super::*;

#[test]
fn picker_rejects_nonlocal_and_unsupported_paths_before_opening() {
    for path in [
        r"\\server\photo.png",
        r"\\?\UNC\share\a.gif",
        r"pic.webp",
        r"C:\pic.jpg:cover.png",
        r"C:\pic.exe",
    ] {
        let err = picker::read(std::path::Path::new(path)).err().unwrap();
        assert!(!err.contains(path));
    }
}

fn capture(d: &Dialog<'_>, name: &str) -> AppResult<()> {
    let Some(dir) = std::env::var_os("ICON_LAYER_EDITOR_CAPTURE") else {
        return Ok(());
    };
    let mut r = RECT::default();
    unsafe { GetWindowRect(d.hwnd, &mut r) }.map_err(error)?;
    let mut buffer = crate::pixels::Dib::new(r.right - r.left, r.bottom - r.top)?;
    send(
        d.hwnd,
        WM_PRINT,
        buffer.dc.0 as usize,
        (PRF_CLIENT | PRF_CHILDREN | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
    );
    let file = std::fs::File::create_new(std::path::Path::new(&dir).join(format!("{name}.png")))
        .map_err(|e| e.to_string())?;
    buffer.image().write(file)?;
    println!(
        "{name}: WM_PRINT {} x {}, dpi = {}",
        buffer.w,
        buffer.h,
        d.layout.get().dpi
    );
    Ok(())
}

fn click(hwnd: HWND) {
    let mut r = RECT::default();
    unsafe { GetClientRect(hwnd, &mut r) }.unwrap();
    let point = ((r.bottom / 2) << 16) | (r.right / 2);
    send(hwnd, WM_LBUTTONDOWN, 1, point as isize);
    send(hwnd, WM_LBUTTONUP, 0, point as isize);
}

fn options(custom: bool, count: usize) -> Options<'static> {
    Options {
        design: Design::Native,
        custom,
        count,
        prepare: &|_| unreachable!("dialog fixtures stop before storage"),
    }
}

fn picture() -> AppResult<std::path::PathBuf> {
    let path = crate::fixture::fresh_dir("icon-editor")?.join("山海 & 月.PNG");
    let image = image::RgbaImage::from_fn(768, 512, |x, y| {
        let (x, y) = (x as f32, y as f32);
        let wave = |w: f32| (x / w).sin();
        let sun = ((x - 442.).powi(2) + (y - 196.).powi(2)).sqrt();
        image::Rgba(if y > 391. + 32. * wave(90.) {
            [18, 48, 86, 255]
        } else if y > 323. + 38. * wave(71.) {
            [35, 90, 126, 255]
        } else if y > 268. + 29. * wave(42.) {
            [99, 154, 177, 255]
        } else if sun < 75. {
            [255, 218, 134, 255]
        } else if y < 92. + 32. * wave(58.) {
            [0, 0, 0, 0]
        } else {
            [252, 137 + (y / 4.) as u8, 122 + (y / 6.) as u8, 255]
        })
    });
    image
        .save_with_format(&path, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(path)
}

#[test]
fn private_crop_session() -> AppResult<()> {
    crate::settings::private_session(session)
}

// Only the host clock is synthetic. Clicks, focus, crop, file decoding and
// all the pixels captured by WM_PRINT go through the production paths.
fn advance(d: &Dialog<'_>, millis: u64) {
    let next = d.motion.clock.get().unwrap() + std::time::Duration::from_millis(millis);
    d.motion.clock.set(Some(next));
    d.animate();
}

// Hit-test the actual child stack on the non-input desktop. In particular,
// neither a projected nor a native button is named as the recipient here.
fn pointer(d: &Dialog<'_>, message: u32, x: i32, y: i32) -> i32 {
    unsafe {
        let mut pt = POINT { x, y };
        assert!(ClientToScreen(d.hwnd, &mut pt).as_bool());
        let mut hwnd = GetCapture();
        if hwnd.is_invalid() {
            hwnd = WindowFromPoint(pt);
        }
        assert!(hwnd == d.hwnd || IsChild(d.hwnd, hwnd).as_bool());
        let mut local = pt;
        assert!(ScreenToClient(hwnd, &mut local).as_bool());
        let msg = MSG {
            hwnd,
            message,
            wParam: WPARAM(usize::from(message != WM_LBUTTONUP)),
            lParam: LPARAM(((local.y << 16) | (local.x & 0xffff)) as isize),
            pt,
            ..Default::default()
        };
        d.dispatch(&msg).unwrap();
        GetDlgCtrlID(hwnd)
    }
}

fn tap(d: &Dialog<'_>, x: i32, y: i32) -> i32 {
    let id = pointer(d, WM_LBUTTONDOWN, x, y);
    pointer(d, WM_LBUTTONUP, x, y);
    id
}

fn paint_progress(d: &Dialog<'_>, t: f64) {
    let mut spring = d.motion.sheet.get();
    let target = spring.target();
    spring.snap(t);
    spring.retarget(target, d.motion.clock.get().unwrap(), true);
    d.motion.sheet.set(spring);
    invalidate(d.child(LAYER));
    unsafe { assert!(UpdateWindow(d.child(LAYER)).as_bool()) };
}

#[test]
fn private_projection_hits() -> AppResult<()> {
    crate::settings::private_session(|owner| {
        let layout = Layout::on(96, rect(0, 0, 850, 680), None)?;
        let image = Image {
            w: 48,
            h: 48,
            data: vec![0xff2057ab; 48 * 48],
        };
        let d = Dialog::open(owner, layout, "测试", &image, &options(false, 3), &|| {
            Ok(())
        })?;
        d.motion.test_clock(true);
        assert_eq!(tap(&d, 75, 372), CLEAN);
        assert!(d.prompt.get() == Some(Prompt::Manual));
        paint_progress(&d, 0.875);
        capture(&d, "manual-875")?;
        // The moving Back is (244,258)..(385,289), over the final Clean.
        let hit = tap(&d, 252, 266);
        println!(
            "(252,266) down id={hit}, Change::Clean={}",
            matches!(*d.result.borrow(), Some(Ok(Some(Change::Clean))))
        );
        assert_eq!(hit, LAYER);
        assert!(!d.done() && d.prompt.get().is_none());
        assert_eq!(d.motion.sheet.get().value(), 0.875);
        advance(&d, 24);
        let reverse = d.motion.sheet.get().value();
        assert!(reverse < 0.875);
        unsafe { assert!(UpdateWindow(d.child(LAYER)).as_bool()) };
        assert_eq!(tap(&d, 75, 372), LAYER);
        assert!(d.prompt.get() == Some(Prompt::Manual));
        assert_eq!(d.motion.sheet.get().value(), reverse);
        assert_eq!(unsafe { GetFocus() }, d.child(CANCEL));

        // The final Clean is not yet there. A held press and the second
        // half of a double click may reach the newly uncovered native HWND.
        assert_eq!(tap(&d, 180, 248), LAYER);
        assert!(!d.done() && d.prompt.get().is_some());
        paint_progress(&d, 0.875);
        assert_eq!(pointer(&d, WM_LBUTTONDOWN, 252, 266), LAYER);
        assert_eq!(unsafe { GetCapture() }, d.child(LAYER));
        advance(&d, 600);
        assert_eq!(pointer(&d, WM_LBUTTONUP, 252, 266), CONFIRM);
        pointer(&d, WM_LBUTTONDBLCLK, 252, 266);
        pointer(&d, WM_LBUTTONUP, 252, 266);
        assert!(!d.done());
        assert_eq!(tap(&d, 180, 259), CONFIRM);
        assert!(d.done());
        assert!(matches!(d.run(owner)?, Some(Change::Clean)));
        drop(d);

        let d = Dialog::open(owner, layout, "测试", &image, &options(true, 3), &|| {
            Ok(())
        })?;
        d.motion.test_clock(true);
        d.zoom(2);
        let crop = d.crop.get();
        assert_eq!(tap(&d, 350, 372), SAVE);
        assert!(d.done());
        assert!(matches!(d.run(owner)?, Some(Change::Replace(_))));
        d.show_prompt(Some(Prompt::Full))?;
        paint_progress(&d, 0.875);
        capture(&d, "full-875")?;
        assert_eq!(tap(&d, 352, 280), LAYER);
        assert!(!d.done() && d.prompt.get().is_none());
        paint_progress(&d, 0.4);
        capture(&d, "full-closing")?;
        assert_eq!(pointer(&d, WM_LBUTTONDOWN, 350, 360), LAYER);
        advance(&d, 600);
        assert_eq!(pointer(&d, WM_LBUTTONUP, 350, 360), SAVE);
        assert_eq!(tap(&d, 350, 360), SAVE);
        assert!(!d.done() && d.crop.get() == crop);
        assert_eq!(tap(&d, 350, 372), SAVE);
        assert!(d.done());
        assert!(matches!(d.run(owner)?, Some(Change::Replace(_))));

        let key = |v: VIRTUAL_KEY| {
            d.dispatch(&MSG {
                hwnd: unsafe { GetFocus() },
                message: WM_KEYDOWN,
                wParam: WPARAM(v.0 as usize),
                ..Default::default()
            })
        };
        d.show_prompt(Some(Prompt::Full))?;
        advance(&d, 72);
        key(VK_ESCAPE)?;
        assert!(d.prompt.get().is_none() && !d.done());
        assert_eq!(unsafe { GetFocus() }, d.child(STAGE));
        advance(&d, 600);
        d.show_prompt(Some(Prompt::Full))?;
        key(VK_TAB)?;
        assert_eq!(unsafe { GetFocus() }, d.child(CONFIRM));
        assert!(!unsafe { IsWindowVisible(d.child(LAYER)) }.as_bool());
        assert_eq!(tap(&d, 320, 254), CANCEL);
        advance(&d, 600);
        d.motion.test_clock(false);
        d.show_prompt(Some(Prompt::Full))?;
        assert!(!unsafe { IsWindowVisible(d.child(LAYER)) }.as_bool());
        assert_eq!(tap(&d, 320, 254), CANCEL);
        d.preferences(true);
        d.show_prompt(Some(Prompt::Full))?;
        assert!(!unsafe { IsWindowVisible(d.child(LAYER)) }.as_bool());
        assert_eq!(unsafe { GetFocus() }, d.child(CANCEL));
        assert_eq!(tap(&d, 180, 259), CONFIRM);
        assert!(d.done());
        assert!(matches!(d.run(owner)?, Some(Change::Clean)));
        Ok(())
    })
}

fn await_import(d: &Dialog<'_>) -> AppResult<()> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(5);
    while d.import.borrow().is_some() {
        if Instant::now() >= deadline {
            return Err("图片读取超时".into());
        }
        std::thread::sleep(Duration::from_millis(5));
        d.poll_import()?;
    }
    Ok(())
}

#[test]
fn private_import_keeps_only_the_last_selection_and_never_saves_while_busy() -> AppResult<()> {
    crate::settings::private_session(|owner| {
        let source = picture()?;
        let large = source.with_file_name("large.bmp");
        image::RgbImage::new(4096, 3072)
            .save(&large)
            .map_err(|e| e.to_string())?;
        let layout = Layout::on(144, rect(0, 0, 1400, 950), None)?;
        let current = Image {
            w: 48,
            h: 48,
            data: vec![0xff2057ab; 48 * 48],
        };
        let open = || {
            Dialog::open(
                owner,
                layout,
                "测试",
                &current,
                &options(true, 1),
                &|| Ok(()),
            )
        };
        let d = open()?;
        d.zoom(2);
        let prior = d.crop.get();
        assert!(unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
        choose_fixture(d.hwnd, large.clone())?;
        d.command(SELECT)?;
        assert!(d.import.borrow().is_some());
        assert!(unsafe { IsWindowEnabled(d.child(SELECT)) }.as_bool());
        for id in [SAVE, RESTORE, CLEAN, RESET] {
            assert!(!unsafe { IsWindowEnabled(d.child(id)) }.as_bool());
            d.command(id)?;
        }
        assert!(!d.done() && !d.restore.get() && d.prompt.get().is_none());
        // A later failure must not publish the first result or reset the crop.
        choose_fixture(d.hwnd, source.with_file_name("missing.png"))?;
        d.command(SELECT)?;
        assert_eq!(await_import(&d).unwrap_err(), "请选择可读取的本地图片。");
        assert_eq!(d.image.borrow().data, current.data);
        assert_eq!(d.crop.get(), prior);
        assert!(unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());

        choose_fixture(d.hwnd, large.clone())?;
        d.command(SELECT)?;
        d.command(SELECT)?; // Cancelling a new picker retains the pending selection.
        await_import(&d)?;
        assert_eq!(d.crop.get().square().side, 3072);
        assert_eq!(d.image.borrow().data.len(), 4096 * 3072);
        choose_fixture(d.hwnd, large)?;
        d.command(SELECT)?;
        send(d.hwnd, WM_CLOSE, 0, 0);
        assert!(d.import.borrow().is_none() && d.run(owner)?.is_none());
        drop(d);
        let next = open()?;
        choose_fixture(next.hwnd, source)?;
        next.command(SELECT)?;
        await_import(&next)?;
        assert_eq!(next.crop.get().square().side, 512);
        Ok(())
    })
}

fn session(owner: HWND) -> AppResult<()> {
    let source = picture()?;
    let layout = Layout::on(144, rect(0, 0, 1400, 950), None)?;
    let current = Image {
        w: 48,
        h: 48,
        data: vec![0xff2057ab; 48 * 48],
    };
    let d = Dialog::open(
        owner,
        layout,
        "山海集",
        &current,
        &options(false, 0),
        &|| Ok(()),
    )?;
    d.motion.test_clock(true);
    assert!(!unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
    assert!(!unsafe { IsWindowVisible(d.child(RESTORE)) }.as_bool());
    assert!(!unsafe { IsWindowVisible(d.child(CLEAN)) }.as_bool());
    click(d.child(SELECT)); // Cancelled picker
    assert!(!d.done() && !d.editable());
    choose_fixture(d.hwnd, source.clone())?;
    click(d.child(SELECT));
    assert!(d.import.borrow().is_some() && !d.editable());
    assert!(!unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
    advance(&d, 84);
    assert!(d.motion.phase.get() > 0.);
    capture(&d, "loading-144")?;
    d.command(SAVE)?;
    assert!(!d.done());
    await_import(&d)?;
    advance(&d, 100);
    assert_eq!(d.motion.status.get(), Status::Ready);
    capture(&d, "ready-144")?;
    choose_fixture(d.hwnd, source.with_file_name("missing.png"))?;
    click(d.child(SELECT));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while d.import.borrow().is_some() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
        send(d.hwnd, WM_TIMER, IMPORT_TIMER, 0);
    }
    advance(&d, 200);
    assert_eq!(d.motion.status.get(), Status::Error);
    assert!(unsafe { IsWindowVisible(d.child(ALERT)) }.as_bool());
    assert!(unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
    capture(&d, "error-144")?;
    click(d.child(SELECT)); // cancelled retry clears feedback, retains good crop
    advance(&d, 600);
    assert_eq!(d.motion.status.get(), Status::Idle);
    assert!(!unsafe { IsWindowVisible(d.child(ALERT)) }.as_bool());
    assert_eq!(d.motion.badge.get().value(), 0.);
    let stage = d.child(STAGE);
    let start = d.crop.get().square();
    assert_eq!((start.left, start.top, start.side), (128, 0, 512));
    assert!(unsafe { IsWindowEnabled(stage) }.as_bool());
    unsafe {
        let _ = SetFocus(Some(d.child(SELECT)));
        let tab = MSG {
            hwnd: d.child(SELECT),
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_TAB.0 as usize),
            ..Default::default()
        };
        assert!(IsDialogMessageW(d.hwnd, &tab).as_bool());
        assert_eq!(GetFocus(), stage);
    }
    let slider = d.child(ZOOM);
    send(slider, TBM_SETPOS, 1, 180);
    send(d.hwnd, WM_HSCROLL, 0, slider.0 as isize);
    assert!(d.crop.get().square().side < 200);
    // A range of native ticks selects one pixel. The release alone can
    // move the image, and must not snap the thumb to the canonical tick.
    let tick = (Crop::SLIDER_MAX - 1) as isize;
    send(slider, TBM_SETPOS, 1, tick);
    send(d.hwnd, WM_HSCROLL, 0, slider.0 as isize);
    let pixel = d.crop.get().square();
    assert_eq!(pixel.side, 1);
    send(stage, WM_LBUTTONDOWN, 1, 0);
    send(stage, WM_LBUTTONUP, 0, layout.frame().side as isize);
    assert_eq!(d.crop.get().square().left, pixel.left - 1);
    assert_eq!(send(slider, TBM_GETPOS, 0, 0), tick);
    let half = (WHEEL_DELTA as usize / 2) << 16;
    send(stage, WM_MOUSEWHEEL, half, 0);
    click(d.child(RESET));
    send(stage, WM_MOUSEWHEEL, half, 0);
    assert_eq!(d.crop.get().square(), start);
    send(stage, WM_MOUSEWHEEL, half * 3, 0);
    let zoomed = d.crop.get().square();
    assert_eq!(zoomed.side, 406);
    send(stage, WM_KEYDOWN, VK_LEFT.0 as usize, 0);
    assert_eq!(d.crop.get().square().left, zoomed.left + 1);
    send(stage, WM_LBUTTONDOWN, 1, (180 << 16) | 250);
    send(stage, WM_MOUSEMOVE, 1, (220 << 16) | 205);
    assert_eq!(unsafe { GetCapture() }, stage);
    let moved = d.crop.get().square();
    assert_eq!((moved.left, moved.top, moved.side), (233, 7, 406));
    advance(&d, 76);
    let grip = d.motion.contact.get().value();
    assert!(grip > 0.7);
    capture(&d, "drag-144")?;
    send(stage, WM_LBUTTONUP, 0, (220 << 16) | 205);
    assert!(unsafe { GetCapture() }.is_invalid());
    advance(&d, 45);
    assert!(d.motion.contact.get().value() < grip);
    advance(&d, 600);
    capture(&d, "crop-144")?;
    println!("slider, reset, wheel, arrow, drag/capture: {start:?} -> {zoomed:?} -> {moved:?}");
    let expected = codec::crop(
        &codec::open(&source)?,
        moved.left,
        moved.top,
        moved.side,
        SIDE,
    )?;
    click(d.child(SAVE));
    let Some(Change::Replace(saved)) = d.run(owner)? else {
        return Err("保存未返回图标".into());
    };
    assert_eq!((saved.w, saved.h), (SIDE, SIDE));
    assert!(saved.data == expected.data && saved.data.contains(&0));
    println!("saved 256px with original alpha and exact selected source area");
    drop(d);

    let work = rect(0, 0, 522, 540);
    let narrow = Layout::on(144, work, None)?;
    assert!(narrow.area.right <= work.right && narrow.area.bottom <= work.bottom);
    let d = Dialog::open(
        owner,
        narrow,
        "回收站（满）",
        &saved,
        &options(true, 12),
        &|| Ok(()),
    )?;
    d.motion.test_clock(true);
    capture(&d, "history-narrow")?;
    click(d.child(CLEAN));
    advance(&d, 66);
    let mid = d.motion.sheet.get().value();
    assert!((0.2..0.99).contains(&mid));
    capture(&d, "opening-066")?;
    click(d.child(CANCEL));
    assert_eq!(d.motion.sheet.get().value(), mid);
    advance(&d, 48);
    let back = d.motion.sheet.get().value();
    assert!(back < mid && back > 0.);
    capture(&d, "reverse-048")?;
    click(d.child(CLEAN));
    assert_eq!(d.motion.sheet.get().value(), back);
    advance(&d, 600);
    assert!(!unsafe { IsWindowVisible(d.child(LAYER)) }.as_bool());
    println!("cleanup: 66ms={mid:.3} reversed+48ms={back:.3}, reopened with continuous position");
    capture(&d, "confirm-narrow")?;
    assert_eq!(unsafe { GetFocus() }, d.child(CANCEL));
    click(d.child(CANCEL));
    advance(&d, 600);
    assert!(d.sheet.borrow().is_none());
    assert!(!d.done() && d.prompt.get().is_none());
    assert!(!unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
    send(d.child(STAGE), WM_KEYDOWN, VK_ADD.0 as usize, 0);
    assert!(unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
    capture(&d, "narrow")?;
    click(d.child(RESTORE));
    assert!(d.restore.get() && !d.done());
    capture(&d, "restore")?;
    click(d.child(CANCEL));
    assert!(!d.restore.get() && !d.done());
    click(d.child(RESTORE));
    click(d.child(SAVE));
    assert!(matches!(d.run(owner)?, Some(Change::Restore)));
    println!("narrow screen: adjusted custom image; restore, back, restore + confirm");
    drop(d);

    let open = || {
        Dialog::open(
            owner,
            layout,
            "山海集",
            &saved,
            &options(true, 0),
            &|| Ok(()),
        )
    };
    let d = Dialog::open(
        owner,
        layout,
        "山海集",
        &saved,
        &options(true, 8192),
        &|| Ok(()),
    )?;
    d.motion.test_clock(false);
    capture(&d, "history-144")?;
    d.show_prompt(Some(Prompt::Full))?;
    assert_eq!(d.motion.sheet.get().value(), 1.);
    assert!(!d.motion.sheet.get().active());
    assert!(!unsafe { IsWindowVisible(d.child(LAYER)) }.as_bool());
    capture(&d, "capacity-144")?;
    click(d.child(CANCEL));
    drop(d);
    let d = open()?;
    send(d.child(STAGE), WM_KEYDOWN, VK_ADD.0 as usize, 0);
    let selected = d.crop.get();
    send(d.child(STAGE), WM_LBUTTONDOWN, 1, 0);
    assert_eq!(unsafe { GetCapture() }, d.child(STAGE));
    send(
        d.hwnd,
        WM_DPICHANGED,
        96 | (96 << 16),
        (&raw const layout.area) as isize,
    );
    assert_eq!(d.layout.get().dpi, 96);
    assert!(unsafe { GetCapture() }.is_invalid());
    send(d.child(STAGE), WM_LBUTTONUP, 0, 100);
    assert_eq!(d.crop.get(), selected);
    unsafe {
        PostMessageW(
            Some(d.child(STAGE)),
            WM_KEYDOWN,
            WPARAM(VK_RETURN.0 as usize),
            LPARAM(0),
        )
    }
    .map_err(error)?;
    assert!(matches!(d.run(owner)?, Some(Change::Replace(_))));
    println!("Tab, 144 -> 96 DPI with unchanged source crop, Enter: OK");
    drop(d);
    // Real shared clock with no active button or slider. In particular,
    // completion of the controls' own tracks must not cancel the host.
    let d = Dialog::open(
        owner,
        layout,
        "山海集",
        &saved,
        &options(true, 1),
        &|| Ok(()),
    )?;
    d.motion.test_clock(true);
    d.motion.clock.set(None);
    d.show_prompt(Some(Prompt::Manual))?;
    let started = std::time::Instant::now();
    let mut frames = 0;
    let mut previous = d.motion.sheet.get().value();
    while d.motion.sheet.get().active() {
        assert!(started.elapsed().as_secs() < 4, "sheet failed to settle");
        let mut msg = MSG::default();
        if unsafe { PeekMessageW(&mut msg, Some(d.hwnd), 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&msg) };
            let x = d.motion.sheet.get().value();
            if previous != x {
                frames += 1;
                previous = x;
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    assert!(frames > 0);
    assert_eq!(previous, 1.);
    assert!(!unsafe { IsWindowVisible(d.child(LAYER)) }.as_bool());
    println!(
        "private editor: {frames} distinct sheet wakes in {:?}",
        started.elapsed()
    );
    drop(d);
    let d = open()?;
    send(d.child(STAGE), WM_KEYDOWN, VK_ADD.0 as usize, 0);
    unsafe {
        PostMessageW(
            Some(d.child(STAGE)),
            WM_KEYDOWN,
            WPARAM(VK_ESCAPE.0 as usize),
            LPARAM(0),
        )
    }
    .map_err(error)?;
    assert!(d.run(owner)?.is_none());
    drop(d);
    let d = Dialog::open(owner, layout, "失效", &saved, &options(true, 0), &|| {
        Err("stale".into())
    })?;
    send(d.hwnd, WM_TIMER, 1, 0);
    assert_eq!(d.run(owner).err().as_deref(), Some("stale"));
    drop(d);
    let d = open()?;
    unsafe { PostQuitMessage(23) };
    assert!(d.run(owner)?.is_none());
    drop(d);
    let mut quit = MSG::default();
    assert!(unsafe { PeekMessageW(&mut quit, None, WM_QUIT, WM_QUIT, PM_REMOVE) }.as_bool());
    assert_eq!(quit.wParam.0, 23);
    let d = open()?;
    unsafe { DestroyWindow(owner) }.map_err(error)?;
    assert!(d.run(owner)?.is_none());
    println!("Escape, stale revision, WM_QUIT(23) repost and owner shutdown: OK");
    Ok(())
}

#[test]
fn private_editor_designs_preserve_crop_and_safe_return() -> AppResult<()> {
    crate::settings::private_session(|owner| {
        let image = codec::open(&picture()?)?;
        let layout = Layout::on(144, rect(0, 0, 1400, 950), None)?;
        for design in Design::ALL {
            let options = Options {
                design,
                ..options(true, 12)
            };
            let d = Dialog::open(owner, layout, "山海集", &image, &options, &|| Ok(()))?;
            d.motion.test_clock(true);
            d.zoom(2);
            let crop = d.crop.get();
            d.status(Status::Ready);
            advance(&d, 400);
            assert_eq!(d.colors.get().design, design);
            capture(&d, &format!("{design:?}-ready"))?;
            assert!(d.show_error("请选择可读取的本地图片。"));
            advance(&d, 400);
            capture(&d, &format!("{design:?}-retry"))?;
            d.show_prompt(Some(Prompt::Full))?;
            advance(&d, 72);
            capture(&d, &format!("{design:?}-transition"))?;
            advance(&d, 500);
            capture(&d, &format!("{design:?}-confirm"))?;
            assert_eq!(unsafe { GetFocus() }, d.child(CANCEL));
            click(d.child(CANCEL));
            d.preferences(true);
            assert!(d.colors.get().contrast && d.sheet.borrow().is_none());
            assert!(!d.motion.enabled() && !d.motion.sheet.get().active());
            d.preferences(false);
            assert_eq!(d.colors.get().design, design);
            assert!(!d.done() && d.editable());
            assert_eq!(d.crop.get(), crop);
            click(d.child(CANCEL));
            assert!(d.run(owner)?.is_none());
        }
        Ok(())
    })
}
