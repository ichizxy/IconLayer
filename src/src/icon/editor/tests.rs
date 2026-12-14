use super::*;

#[test]
fn crop_covers_corners_without_losing_small_sources() {
    for (w, h) in [(1, 1), (1, 12), (16, 16), (451, 1267), (16384, 800)] {
        let src = Image { w, h, data: vec![] };
        let crop = Crop::centered(&src);
        assert_eq!(crop.slider(&src), 0);
        assert_eq!(crop.at_slider(&src, 1000).side, 1);
        for tick in [0, 1, 125, 750, 999, 1000] {
            let c = crop.at_slider(&src, tick);
            assert!((1..=w.min(h)).contains(&c.side));
            let a = c.shifted(&src, -w, -h);
            let b = a.shifted(&src, w, h);
            assert_eq!((a.left, a.top), (0, 0));
            assert_eq!((b.left + b.side, b.top + b.side), (w, h));
        }
    }
}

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

fn session(owner: HWND) -> AppResult<()> {
    let source = picture()?;
    let layout = Layout::on(144, rect(0, 0, 1400, 950), None)?;
    let current = Image {
        w: 48,
        h: 48,
        data: vec![0xff2057ab; 48 * 48],
    };
    let d = Dialog::open(owner, layout, "山海集", &current, false, 0, &|| Ok(()))?;
    assert!(!unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
    assert!(!unsafe { IsWindowVisible(d.child(RESTORE)) }.as_bool());
    assert!(!unsafe { IsWindowVisible(d.child(CLEAN)) }.as_bool());
    click(d.child(SELECT)); // Cancelled picker
    assert!(!d.done() && !d.editable());
    choose_fixture(d.hwnd, source.clone())?;
    click(d.child(SELECT));
    let stage = d.child(STAGE);
    let start = d.crop.get();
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
    assert!(d.crop.get().side < 200);
    click(d.child(RESET));
    assert_eq!(d.crop.get(), start);
    send(stage, WM_MOUSEWHEEL, 240 << 16, 0);
    let zoomed = d.crop.get();
    assert!(zoomed.side < start.side);
    send(stage, WM_KEYDOWN, VK_LEFT.0 as usize, 0);
    assert_eq!(d.crop.get().left, zoomed.left + 1);
    send(stage, WM_LBUTTONDOWN, 1, (180 << 16) | 250);
    send(stage, WM_MOUSEMOVE, 1, (220 << 16) | 205);
    assert_eq!(unsafe { GetCapture() }, stage);
    let moved = d.crop.get();
    assert!(moved.left > zoomed.left && moved.top < zoomed.top);
    capture(&d, "drag-144")?;
    send(stage, WM_LBUTTONUP, 0, (220 << 16) | 205);
    assert!(unsafe { GetCapture() }.is_invalid());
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
    let d = Dialog::open(owner, narrow, "回收站（满）", &saved, true, 12, &|| Ok(()))?;
    capture(&d, "history-narrow")?;
    click(d.child(CLEAN));
    capture(&d, "confirm-narrow")?;
    assert_eq!(unsafe { GetFocus() }, d.child(CANCEL));
    click(d.child(CANCEL));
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

    let open = || Dialog::open(owner, layout, "山海集", &saved, true, 0, &|| Ok(()));
    let d = Dialog::open(owner, layout, "山海集", &saved, true, 8192, &|| Ok(()))?;
    capture(&d, "history-144")?;
    d.show_prompt(Some(Prompt::Full))?;
    capture(&d, "capacity-144")?;
    click(d.child(CANCEL));
    drop(d);
    let d = open()?;
    send(d.child(STAGE), WM_KEYDOWN, VK_ADD.0 as usize, 0);
    let selected = d.crop.get();
    send(
        d.hwnd,
        WM_DPICHANGED,
        96 | (96 << 16),
        (&raw const layout.area) as isize,
    );
    assert_eq!(d.layout.get().dpi, 96);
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
    let d = Dialog::open(owner, layout, "失效", &saved, true, 0, &|| {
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
