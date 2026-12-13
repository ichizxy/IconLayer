use super::*;
use shell::drag_drop;

#[test]
#[ignore = "private HWND; recycles and restores only unique test files"]
fn plain_drop_on_windows_bin_restores_only_test_files() {
    std::thread::spawn(|| check().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check() -> Result<()> {
    let _desktop = IsolatedDesktop::enter()?;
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
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("recycle-drop-{nonce}"));
    fs::create_dir_all(&dir)?;
    let file = dir.join(format!("recycle-probe-{nonce}.txt"));
    let keep = dir.join("keep.txt");
    fs::write(&file, b"recycle drop fixture")?;
    fs::write(&keep, b"neighbor")?;
    let shortcut = dir.join(format!("shortcut-probe-{nonce}.lnk"));
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(shell::wide(&keep).as_ptr()))?;
        link.cast::<IPersistFile>()?
            .Save(PCWSTR(shell::wide(&shortcut).as_ptr()), true)?;
    }
    let link_bytes = fs::read(&shortcut)?;
    let bin = Path::new(shell::recycle_bin::PATH);
    let probe = Probe::new_in(
        &[&file, bin, &keep, &shortcut],
        true,
        Some(dir.join("layout.json")),
    )?;
    probe.state.bind_transfer(probe.hwnd)?;
    let target = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let point = |path: &Path| {
        let m = probe.state.model.borrow();
        let id = m.entries.iter().find(|e| e.path == path).unwrap().id;
        center(m.visuals.iter().find(|v| v.item.id == id).unwrap().icon)
    };
    let (from, to) = (point(&file), point(bin));
    let at = screen(probe.hwnd, to);
    let dest = POINTL { x: at.x, y: at.y };
    // Exercise the real WM_LBUTTONDOWN -> WM_MOUSEMOVE -> OLE transition.
    let armed = Rc::new(Cell::new(false));
    let flag = armed.clone();
    let receiver = target.clone();
    let state = probe.state.clone();
    let hwnd = probe.hwnd;
    let frames = dir.clone();
    let capture = move |name: &str| -> Result<Vec<u32>> {
        let mut model = state.model.borrow_mut();
        model.paint(hwnd, &*state.host)?;
        let id = model.entries.iter().find(|e| e.path == bin).unwrap().id;
        let rect = model
            .visuals
            .iter()
            .find(|v| v.item.id == id)
            .unwrap()
            .item
            .icon;
        let pixels = model.render.presented_icon(rect);
        write_bitmap(&frames.join(name), rect, &pixels)?;
        Ok(pixels)
    };
    let src = file.clone();
    drag_drop::with_drag_driver_for_test(
        move |data, source, offer| {
            let before = capture("bin-idle.bmp")?;
            let mut effect = offer;
            unsafe {
                receiver.DragEnter(data, MK_LBUTTON, dest, &mut effect)?;
            }
            assert_eq!(effect, DROPEFFECT_MOVE, "plain hover must be a native move");
            assert!(src.is_file(), "hover recycled the source");
            assert_ne!(
                before,
                capture("bin-hover.bmp")?,
                "the actual target must light up"
            );
            effect = offer;
            unsafe {
                receiver.DragOver(MK_LBUTTON | MK_SHIFT, dest, &mut effect)?;
            }
            assert_eq!(effect, DROPEFFECT_NONE, "Shift must not permanently delete");
            unsafe {
                receiver.DragLeave()?;
            }
            assert_eq!(
                unsafe { source.QueryContinueDrag(true, MK_LBUTTON) },
                DRAGDROP_S_CANCEL
            );
            flag.set(true);
            Ok((DRAGDROP_S_CANCEL, DROPEFFECT_NONE))
        },
        || gesture(&probe, from, to, MODIFIERKEYS_FLAGS(0)),
    );
    assert!(armed.get(), "plain drag onto bin did not enter OLE");
    assert_eq!(fs::read(&file)?, b"recycle drop fixture");
    let stale = dir.join("replaced.txt");
    fs::write(&stale, b"old")?;
    let stale_data = drag_drop::explorer_file_data_for_test(probe.hwnd, &stale)?;
    let mut move_effect = DROPEFFECT_MOVE;
    unsafe {
        target.DragEnter(&stale_data, MK_LBUTTON, dest, &mut move_effect)?;
    }
    assert_eq!(move_effect, DROPEFFECT_MOVE);
    fs::rename(&stale, dir.join("original.txt"))?;
    fs::write(&stale, b"new")?;
    unsafe {
        target.Drop(&stale_data, MODIFIERKEYS_FLAGS(0), dest, &mut move_effect)?;
    }
    assert_eq!(move_effect, DROPEFFECT_NONE);
    assert_eq!(fs::read(&stale)?, b"new");
    // A real Explorer data object dropped at the same production hit.
    let data = drag_drop::explorer_file_data_for_test(probe.hwnd, &file)?;
    let offer = DROPEFFECT(DROPEFFECT_MOVE.0 | DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0);
    let mut effect = offer;
    unsafe {
        target.DragEnter(&data, MK_LBUTTON, dest, &mut effect)?;
    }
    assert_eq!(effect, DROPEFFECT_MOVE);
    effect = offer;
    unsafe {
        target.Drop(&data, MODIFIERKEYS_FLAGS(0), dest, &mut effect)?;
    }
    eprintln!(
        "native Drop returned {}, source present={}",
        effect.0,
        file.exists()
    );
    assert!(
        !file.try_exists()?,
        "native target did not recycle the fixture"
    );
    restore(&file)?;
    assert_eq!(fs::read(&file)?, b"recycle drop fixture");
    let link_at = point(&shortcut);
    mouse(probe.hwnd, WM_LBUTTONDOWN, from, MK_LBUTTON);
    mouse(probe.hwnd, WM_LBUTTONUP, from, MODIFIERKEYS_FLAGS(0));
    mouse(probe.hwnd, WM_LBUTTONDOWN, link_at, MK_LBUTTON | MK_CONTROL);
    mouse(probe.hwnd, WM_LBUTTONUP, link_at, MK_CONTROL);
    assert_eq!(probe.state.model.borrow().input.selected().len(), 2);
    let receiver = target.clone();
    let src = file.clone();
    drag_drop::with_drag_driver_for_test(
        move |data, source, offer| {
            let mut effect = offer;
            let keys = MODIFIERKEYS_FLAGS(0);
            unsafe {
                receiver.DragEnter(data, MK_LBUTTON, dest, &mut effect)?;
            }
            assert_eq!(effect, DROPEFFECT_MOVE);
            let status = unsafe { source.QueryContinueDrag(false, keys) };
            assert_eq!(status, DRAGDROP_S_DROP);
            effect = offer;
            unsafe {
                receiver.Drop(data, keys, dest, &mut effect)?;
            }
            eprintln!(
                "local native Drop returned {}, source present={}",
                effect.0,
                src.exists()
            );
            Ok((status, effect))
        },
        || gesture(&probe, from, to, MODIFIERKEYS_FLAGS(0)),
    );
    let last = probe.state.model.borrow().last.clone();
    eprintln!("local source completion: {last}");
    restore(&file)?;
    restore(&shortcut)?;
    assert_eq!(fs::read(&file)?, b"recycle drop fixture");
    assert_eq!(fs::read(&shortcut)?, link_bytes);
    assert_eq!(last["effect"], "move");
    assert_eq!(fs::read(keep)?, b"neighbor");
    // The bin can still be moved across the desktop as an ordinary item.
    gesture(&probe, to, Point { x: 610, y: 65 }, MODIFIERKEYS_FLAGS(0));
    assert_ne!(point(bin), to);
    println!(
        "Verified external, local multi-select, cancellation, same-name replacement and bin placement: {}",
        dir.display()
    );
    Ok(())
}

#[test]
#[ignore = "private HWND; renders the local drag and cancels without dropping"]
fn recycle_drag_image_before_hover_and_escape() {
    std::thread::spawn(|| image_check().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn image_check() -> Result<()> {
    let _desktop = IsolatedDesktop::enter()?;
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
    let dir = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!(
            "recycle-image-{}",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
    fs::create_dir_all(&dir)?;
    let file = dir.join("Note.txt");
    fs::write(&file, b"cancel me")?;
    let probe = Probe::new_in_at(
        &[&file, Path::new(shell::recycle_bin::PATH)],
        true,
        Some(dir.join("layout.json")),
        |i| Point {
            x: 90 + 300 * i as i32,
            y: 170,
        },
    )?;
    probe.state.bind_transfer(probe.hwnd)?;
    let receiver = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let state = probe.state.clone();
    let hwnd = probe.hwnd;
    let (icon, bin) = {
        let m = state.model.borrow();
        (m.visuals[0].icon, m.visuals[1].icon)
    };
    let grab = center(icon);
    let from = Point {
        x: grab.x - 7,
        y: grab.y + 3,
    };
    let before = Point {
        x: from.x + 150,
        y: from.y - 90,
    };
    let to = center(bin);
    let over = Point {
        x: to.x + 5,
        y: to.y,
    };
    let translated = move |p: Point| {
        icon.translated(Point {
            x: p.x - from.x,
            y: p.y - from.y,
        })
    };
    let coord = move |p| {
        let at = screen(hwnd, p);
        POINTL { x: at.x, y: at.y }
    };
    let out = dir.clone();
    let frame = move |name: &str, sample: Rect| -> Result<Vec<u8>> {
        let mut m = state.model.borrow_mut();
        m.paint(hwnd, &*state.host)?;
        if !name.is_empty() {
            let rect = Rect {
                left: 0,
                top: 0,
                right: 540,
                bottom: 340,
            };
            write_bitmap(&out.join(name), rect, &m.render.presented_icon(rect))?;
        }
        m.render.presented_rgba(sample)
    };
    let idle_bin = frame("", translated(over))?;
    let blank = frame("", translated(before))?;
    // Independent control: a foreign drag highlights the same target but
    // carries no local source image on our layer.
    let data = drag_drop::explorer_file_data_for_test(hwnd, &file)?;
    let mut effect = DROPEFFECT_MOVE;
    unsafe {
        receiver.DragEnter(&data, MK_LBUTTON, coord(over), &mut effect)?;
    }
    assert_eq!(effect, DROPEFFECT_MOVE);
    let highlighted = frame("", translated(over))?;
    assert_ne!(highlighted, idle_bin);
    unsafe {
        receiver.DragLeave()?;
    }

    mouse(hwnd, WM_LBUTTONDOWN, from, MK_LBUTTON);
    mouse(hwnd, WM_MOUSEMOVE, before, MK_LBUTTON);
    let expected = frame("1-before.bmp", translated(before))?;
    let ink: Vec<_> = (0..expected.len())
        .step_by(4)
        .filter(|&i| blank[i + 3] <= 1 && (50..220).contains(&expected[i + 3]))
        .collect();
    assert!(
        ink.len() > 40,
        "no translucent source image at the press offset before entry"
    );
    let hover_frame = frame.clone();
    let seen = Rc::new(Cell::new(false));
    let called = seen.clone();
    drag_drop::with_drag_driver_for_test(
        move |data, source, offer| {
            let mut effect = offer;
            unsafe {
                receiver.DragEnter(data, MK_LBUTTON, coord(to), &mut effect)?;
            }
            assert_eq!(effect, DROPEFFECT_MOVE);
            effect = offer;
            unsafe {
                receiver.DragOver(MK_LBUTTON, coord(over), &mut effect)?;
            }
            assert_eq!(effect, DROPEFFECT_MOVE);
            let actual = hover_frame("2-hover.bmp", translated(over))?;
            // The very same premultiplied ghost pixels, moved by the cursor delta,
            // must now be composited over the independently captured bin highlight.
            let same = ink
                .iter()
                .filter(|&&i| {
                    (0..4).all(|c| {
                        let ref_pixel = expected[i + c] as i32
                            + (highlighted[i + c] as i32 * (255 - expected[i + 3] as i32) + 127)
                                / 255;
                        (actual[i + c] as i32 - ref_pixel).abs() <= 4
                    })
                })
                .count();
            assert!(
                same * 100 >= ink.len() * 95,
                "ghost mismatch: {same}/{}",
                ink.len()
            );
            let status = unsafe { source.QueryContinueDrag(true, MK_LBUTTON) };
            assert_eq!(status, DRAGDROP_S_CANCEL);
            unsafe {
                receiver.DragLeave()?;
            }
            called.set(true);
            Ok((status, DROPEFFECT_NONE))
        },
        || with_left_held(|| mouse(hwnd, WM_MOUSEMOVE, to, MK_LBUTTON)),
    );
    assert!(seen.get());
    assert_eq!(frame("3-escape.bmp", translated(over))?, idle_bin);
    assert_eq!(frame("", translated(before))?, blank);
    let m = probe.state.model.borrow();
    assert!(m.inspect()["drag"].is_null());
    assert_eq!(m.visuals[0].icon, icon);
    assert_eq!(fs::read(&file)?, b"cancel me");
    println!("before / hover / Esc frames: {}", dir.display());
    Ok(())
}

fn restore(file: &Path) -> Result<()> {
    let powershell = crate::desktop::known_folder_path(&FOLDERID_System)?
        .join("WindowsPowerShell/v1.0/powershell.exe");
    let restore = std::process::Command::new(powershell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"
$ErrorActionPreference = 'Stop'
$f = [IO.FileInfo]$env:DESKTOP_RECYCLE_PROBE
$bin = (New-Object -ComObject Shell.Application).Namespace(10)
$m = @($bin.Items() | Where-Object {
    $_.ExtendedProperty('System.Recycle.DeletedFrom') -eq $f.DirectoryName -and
    ($_.Name -eq $f.Name -or $_.Name -eq $f.BaseName)
})
if ($m.Count -ne 1 -or $f.Exists) { throw 'No unique fixture to restore' }
$m[0].InvokeVerb('undelete')
"#,
        ])
        .env("DESKTOP_RECYCLE_PROBE", file)
        .output()?;
    if !restore.status.success() {
        return Err(format!(
            "restore {}: {}",
            file.display(),
            String::from_utf8_lossy(&restore.stderr)
        )
        .into());
    }
    let end = Instant::now() + Duration::from_secs(5);
    while !file.is_file() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(25));
    }
    if !file.is_file() {
        return Err(format!("fixture was not restored: {}", file.display()).into());
    }
    Ok(())
}
