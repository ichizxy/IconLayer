//! Only capture windows on a newly created, non-input desktop. Stop at
//! Native::track or presenter::exercise; no dispatch callback exists here.
use super::*;
use windows::Win32::System::{Com::CoCreateGuid, LibraryLoader::GetModuleHandleW};

thread_local! {
    static TARGET: Cell<Option<(HMENU, u32)>> = const { Cell::new(None) };
    static INITIALIZED: Cell<bool> = const { Cell::new(false) };
    static SHOWN: Cell<Option<bool>> = const { Cell::new(None) };
}

unsafe extern "system" fn owner(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_TIMER
        && INITIALIZED.get()
        && let Some((root, source)) = TARGET.get()
    {
        // Observe immediately before probe::message captures the visible
        // #32768 window and cancels it with EndMenu.
        let slot = layout::plain_slot(root, EMPTY_BIN, source).ok().flatten();
        SHOWN.set(slot.and_then(|pos| {
            let state = unsafe { GetMenuState(root, pos, MF_BYPOSITION) };
            (state != u32::MAX).then_some(state & (MF_DISABLED | MF_GRAYED).0 == 0)
        }));
    }
    let handled = forward(hwnd, msg, w, l);
    if msg == WM_INITMENUPOPUP && TARGET.get().is_some_and(|(root, _)| root.0 as usize == w.0) {
        INITIALIZED.set(true);
    }
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, w, l) })
}

#[test]
#[ignore = "owned non-input desktop: capture native and drawn bin menus, then cancel"]
fn shell_bin_private_popup() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::private(|| {
        assert!(crate::check::isolated());
        let out = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name(format!(
                "bin-popup-{:?}",
                unsafe { CoCreateGuid() }.map_err(error)?
            ));
        std::fs::create_dir(&out).map_err(|e| e.to_string())?;
        println!("private_popup_dir={}", out.display());
        let hwnd = unsafe {
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(None).map_err(error)?.into(),
                lpszClassName: w!("RustIconLayer.BinMenuTest"),
                lpfnWndProc: Some(owner),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(error(windows::core::Error::from_thread()));
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.lpszClassName,
                w!(""),
                WS_POPUP,
                24,
                24,
                200,
                200,
                None,
                None,
                Some(class.hInstance),
                None,
            )
            .map_err(error)?;
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetFocus(Some(hwnd));
            hwnd
        };
        let result = capture(hwnd, &out);
        unsafe { DestroyWindow(hwnd) }.map_err(error)?;
        result
    })
}

fn capture(hwnd: HWND, out: &std::path::Path) -> AppResult<()> {
    let item = bin();
    let mut req = request(&item);
    req.owner = hwnd;
    req.at = POINT { x: 60, y: 60 };
    let ops = Operations::new(hwnd, false)?;
    for (enabled, name) in [(true, "full"), (false, "empty")] {
        req.mode = Mode::Native;
        let context = shell::context(std::slice::from_ref(&item.source), None, hwnd)?;
        let mut native = Native::query(&req, context)?;
        let (source, initial, before) = read(&native)?;
        // Inject the same slot used by prepare_bin; never grant live
        // operations to the isolated test or exercise the real invocation.
        native.empty = catalog::EmptyBin::attach(&native, enabled)?;
        let policy = Policy::new(&req, &ops, view());
        for (mode, style) in [
            (Mode::Builtin, presenter::Style::Builtin),
            (Mode::Custom, presenter::Style::Custom),
        ] {
            req.mode = mode;
            let catalog = Catalog::new(&req, &native, &policy)?;
            let png = out.join(format!("{}-{name}.png", mode.name()));
            assert_eq!(
                presenter::exercise(hwnd, req.at, &catalog.rows, style, &|| true, None, &png)?,
                None
            );
        }
        req.mode = Mode::Native;
        TARGET.set(Some((native.popup.0, source)));
        INITIALIZED.set(false);
        SHOWN.set(None);
        probe::exercise(
            hwnd,
            out,
            &format!("native-{name}"),
            probe::Action::Cancel,
            || {
                assert_eq!(native.track(&req, Some(&policy), &|| Ok(()))?, None);
                Ok(())
            },
        )?;
        TARGET.set(None);
        assert!(INITIALIZED.get());
        assert_eq!(SHOWN.get(), Some(enabled));
        assert_eq!(read(&native)?, (EMPTY_BIN, enabled, before));
        println!(
            "injected={name} shell_enabled={initial} after_WM_INITMENUPOPUP={enabled} unique=true EndMenu=cancel commands=0"
        );
    }
    Ok(())
}
