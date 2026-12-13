//! Real click, inline edit and Shell SetNameOf on a disposable file.
use super::*;
use windows::Win32::UI::Controls::{EM_GETSEL, EM_REPLACESEL};

struct EditStep {
    owner: HWND,
    commit: bool,
    click_away: bool,
    frame: PathBuf,
    bounds: Option<RECT>,
    selection: Option<(usize, usize)>,
}
thread_local! { static STEP: RefCell<Option<EditStep>> = const {RefCell::new(None)}; }

unsafe extern "system" fn fill_edit(_: HWND, _: u32, timer: usize, _: u32) {
    unsafe {
        STEP.with(|slot| {
            let mut state = slot.borrow_mut();
            let Some(step) = state.as_mut() else {
                return;
            };
            let edit = HWND(keys::GetFocus());
            if edit.is_invalid() || GetWindow(edit, GW_OWNER).ok() != Some(step.owner) {
                return;
            }
            let mut class = [0u16; 32];
            let n = GetClassNameW(edit, &mut class) as usize;
            if !String::from_utf16_lossy(&class[..n]).eq_ignore_ascii_case("edit") {
                return;
            }
            let mut bounds = RECT::default();
            if GetWindowRect(edit, &mut bounds).is_ok() {
                step.bounds = Some(bounds);
                let size = Rect {
                    left: 0,
                    top: 0,
                    right: bounds.right - bounds.left,
                    bottom: bounds.bottom - bounds.top,
                };
                // WM_PRINT paints only this fixture-owned edit, even on a non-input desktop.
                let screen = GetDC(Some(edit));
                let dc = CreateCompatibleDC(Some(screen));
                let bm = CreateCompatibleBitmap(screen, size.right, size.bottom);
                let old = SelectObject(dc, bm.into());
                SendMessageW(
                    edit,
                    WM_PRINT,
                    Some(WPARAM(dc.0 as usize)),
                    Some(LPARAM(
                        (PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
                    )),
                );
                let pixels = (0..size.bottom)
                    .flat_map(|y| (0..size.right).map(move |x| GetPixel(dc, x, y).0))
                    .collect::<Vec<_>>();
                let _ = write_bitmap(&step.frame, size, &pixels);
                SelectObject(dc, old);
                let _ = DeleteObject(bm.into());
                let _ = DeleteDC(dc);
                ReleaseDC(Some(edit), screen);
            }
            let _ = KillTimer(None, timer);
            let (mut start, mut end) = (0u32, 0u32);
            SendMessageW(
                edit,
                EM_GETSEL,
                Some(WPARAM((&mut start as *mut u32) as usize)),
                Some(LPARAM((&mut end as *mut u32) as isize)),
            );
            step.selection = Some((start as usize, end as usize));
            let name = if step.click_away {
                w!("短名")
            } else {
                w!("验收完成")
            };
            SendMessageW(
                edit,
                EM_REPLACESEL,
                Some(WPARAM(1)),
                Some(LPARAM(name.as_ptr() as isize)),
            );
            if step.click_away {
                let at = LPARAM(10 | (300 << 16));
                let _ = PostMessageW(Some(step.owner), WM_LBUTTONDOWN, WPARAM(1), at);
                let _ = PostMessageW(Some(step.owner), WM_LBUTTONUP, WPARAM(0), at);
                return;
            }
            let key = if step.commit {
                keys::VK_RETURN
            } else {
                keys::VK_ESCAPE
            };
            let _ = PostMessageW(Some(edit), WM_KEYDOWN, WPARAM(key as usize), LPARAM(1));
        });
    }
}

#[test]
#[ignore = "owned HWND on a private desktop; renames only its own scratch file"]
fn selected_file_reveals_full_name_and_f2_renames_it() -> Result<()> {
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
    let stem = "04 这是一段用于观察中文长名称如何自动换行和截断的测试文件名";
    let root = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!(
            "single-rename-{}",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
    fs::create_dir_all(&root)?;
    let path = root.join(format!("{stem}.txt"));
    fs::write(&path, b"private rename witness")?;
    // Repeat the reference Shell sample at its measured 144-DPI spacing / image size.
    let mut probe = Probe::new_in_area(
        &[&path],
        true,
        Some(root.join("layout.json")),
        (
            RECT {
                left: 0,
                top: 0,
                right: 850,
                bottom: 640,
            },
            144,
        ),
        |_| Point { x: 365, y: 2 },
    )?;
    {
        let mut m = probe.state.model.borrow_mut();
        m.profile.grid.step = Point { x: 115, y: 150 };
        m.profile.icon = 74;
        m.profile.checkboxes = true;
        m.profile.inset = Point { x: 20, y: 5 };
        m.layout()?;
    }
    probe.use_click_target(&path)?;
    let snapshot = |name: &str| -> Result<Rect> {
        let mut m = probe.state.model.borrow_mut();
        m.paint(probe.hwnd, &*probe.host)?;
        let bounds = m.profile.grid.bounds;
        let rgba = m.render.presented_rgba(bounds)?;
        let pixels = rgba
            .chunks_exact(4)
            .map(|p| {
                let channel =
                    |i: usize, matte: u16| p[i] + (matte * (255 - p[3]) as u16 / 255) as u8;
                u32::from_le_bytes([channel(0, 32), channel(1, 48), channel(2, 64), 0])
            })
            .collect::<Vec<_>>();
        write_bitmap(&root.join(name), bounds, &pixels)?;
        let v = &m.visuals[0];
        Ok(v.label_bounds(m.input.raised()))
    };
    let compact = snapshot("1-compact.bmp")?;
    unsafe {
        SendMessageW(
            probe.hwnd,
            WM_LBUTTONDOWN,
            Some(WPARAM(1)),
            Some(probe.point),
        );
        SendMessageW(probe.hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(probe.point));
    }
    unsafe {
        SendMessageW(probe.hwnd, WM_SETFOCUS, None, None);
    }
    let expanded = snapshot("2-selected.bmp")?;
    assert!(expanded.bottom > compact.bottom);
    assert_eq!(compact.top, expanded.top);
    assert!(
        (compact.left - expanded.left).abs() <= 3 && (compact.right - expanded.right).abs() <= 3
    );

    {
        let m = probe.state.model.borrow();
        let bounds = m.profile.grid.bounds;
        assert_eq!(expanded.intersection(bounds), Some(expanded));
        assert_eq!(m.input.raised(), Some(probe.id));
        assert_eq!(
            m.input.hit(
                &m.hit_layout(),
                Point {
                    x: (expanded.left + expanded.right) / 2,
                    y: (expanded.top + expanded.bottom) / 2
                }
            ),
            Some(probe.id)
        );
    }
    for commit in [false, true] {
        STEP.with(|slot| {
            slot.replace(Some(EditStep {
                owner: probe.hwnd,
                commit,
                click_away: false,
                selection: None,
                bounds: None,
                frame: root.join("2-inline-edit.bmp"),
            }))
        });
        unsafe {
            // This non-input Win32 desktop cannot acquire the user's keyboard focus.
            SendMessageW(probe.hwnd, WM_SETFOCUS, None, None);
            let timer = SetTimer(None, 0, 30, Some(fill_edit));
            assert_ne!(timer, 0);
            if !commit {
                SendMessageW(
                    probe.hwnd,
                    WM_KEYDOWN,
                    Some(WPARAM(keys::VK_F2 as usize)),
                    Some(LPARAM(1)),
                );
            } else {
                let (x, y) = (
                    (expanded.left + expanded.right) / 2,
                    (expanded.top + expanded.bottom) / 2,
                );
                let at = LPARAM((x | (y << 16)) as isize);
                SendMessageW(probe.hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(at));
                SendMessageW(probe.hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(at));
                assert!(probe.state.model.borrow().pending_label_edit.is_some());
                SendMessageW(probe.hwnd, WM_TIMER, Some(WPARAM(LABEL_EDIT_TIMER)), None);
            }
            let _ = KillTimer(None, timer);
        }
        let step = STEP.with(|slot| slot.take()).unwrap();
        assert_eq!(step.selection, Some((0, stem.encode_utf16().count())));
        let box_rect = step.bounds.expect("inline edit rectangle");
        println!("compact={compact:?} selected={expanded:?} inline={box_rect:?}");
        let mut origin = POINT::default();
        unsafe {
            ClientToScreen(probe.hwnd, &mut origin).ok()?;
        }
        assert!((box_rect.top - origin.y - expanded.top).abs() <= 3);
        assert!((box_rect.left - origin.x - expanded.left).abs() <= 7);
        if !commit {
            assert_eq!(fs::read(&path)?, b"private rename witness");
        }
    }
    assert!(!path.exists());
    assert_eq!(
        fs::read(root.join("验收完成.txt"))?,
        b"private rename witness"
    );
    let new_label = snapshot("3-renamed.bmp")?;
    let m = probe.state.model.borrow();
    assert_eq!(m.input.selected(), &BTreeSet::from([probe.id]));
    assert_eq!(m.entries[0].path, root.join("验收完成.txt"));
    assert_ne!(expanded, new_label);
    drop(m);
    STEP.with(|slot| {
        slot.replace(Some(EditStep {
            owner: probe.hwnd,
            commit: true,
            click_away: true,
            selection: None,
            bounds: None,
            frame: root.join("4-short-edit.bmp"),
        }))
    });
    unsafe {
        SendMessageW(probe.hwnd, WM_SETFOCUS, None, None);
        let timer = SetTimer(None, 0, 30, Some(fill_edit));
        SendMessageW(
            probe.hwnd,
            WM_KEYDOWN,
            Some(WPARAM(keys::VK_F2 as usize)),
            Some(LPARAM(1)),
        );
        let _ = KillTimer(None, timer);
    }
    let short = STEP.with(|slot| slot.take()).unwrap();
    assert_eq!(short.selection, Some((0, 4)));
    let size = short.bounds.unwrap();
    assert!(size.bottom - size.top < expanded.bottom - expanded.top);
    assert_eq!(fs::read(root.join("短名.txt"))?, b"private rename witness");
    println!(
        "single-file before / selected / renamed: {}",
        root.display()
    );
    Ok(())
}
