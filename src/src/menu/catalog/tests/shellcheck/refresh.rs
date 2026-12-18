//! Exercise real TrackPopupMenuEx on our non-input desktop. Stop at
//! selection: never invoke the live provider or send system-wide input.
use super::*;

const TIMER: usize = 0x7aba;
thread_local! {
    static STATE: Cell<(u32,u32)> = Cell::default();
    static HIGHLIGHT: Cell<Option<HMENU>> = Cell::default();
}

pub(super) fn observe(w: WPARAM, l: LPARAM) {
    let flags = (w.0 >> 16) as u32;
    let active = l.0 != 0
        && w.0 as u32 & 0xffff == STATE.get().0
        && flags & (MF_POPUP | MF_SEPARATOR | MF_DISABLED | MF_GRAYED).0 == 0;
    HIGHLIGHT.set(active.then_some(HMENU(l.0 as _)));
}

unsafe extern "system" fn tick(hwnd: HWND, _: u32, _: usize, _: u32) {
    unsafe {
        let (id, ticks) = STATE.get();
        STATE.set((id, ticks + 1));
        if ticks > 30 {
            let _ = EndMenu();
            return;
        }
        let key = if let Some(menu) = HIGHLIGHT.get() {
            let state = GetMenuState(menu, id, MF_BYCOMMAND);
            if state == u32::MAX
                || state & (MF_DISABLED | MF_GRAYED | MF_POPUP | MF_SEPARATOR).0 != 0
                || state & MFS_HILITE.0 == 0
            {
                let _ = EndMenu();
                return;
            }
            VK_RETURN
        } else {
            VK_DOWN
        };
        let _ = PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(key.0 as _), LPARAM(1));
    }
}

#[test]
#[ignore = "live desktop background on a private desktop; resolve only, no invocation"]
fn private_refresh_sequence() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::private(|| {
        with_owner("rapid-refresh", |hwnd| {
            let dir = Bound::directory(std::path::Path::new(&shell::desktop_directory(false)?))?;
            let req = Request {
                items: &[],
                mode: Mode::Native,
                owner: hwnd,
                at: POINT { x: 60, y: 50 },
                ..request(&dir)
            };
            for round in 0..54 {
                let mut report = Report::default();
                let native = Native::query_original(
                    &req,
                    false,
                    Some(Default::default()),
                    &mut report,
                    &|| dir.validate(),
                )?;
                let menu = native.popup.0;
                let submenu = desktop_submenu::Submenu::attach(menu)?;
                let row = entries(&native)?
                    .into_iter()
                    .find(|r| r.raw.as_deref() == Some("refresh"))
                    .ok_or("missing refresh")?;
                if round == 0 {
                    println!(
                        "source={} shell_dll_loaded={}",
                        report.source,
                        unsafe { GetModuleHandleW(w!("shell.dll")) }.is_ok()
                    );
                }
                HIGHLIGHT.set(None);
                STATE.set((row.id, 0));
                let focus = unsafe { GetFocus() };
                assert_ne!(unsafe { SetTimer(Some(hwnd), TIMER, 15, Some(tick)) }, 0);
                let pick =
                    native.track_original(&req, Some(submenu), &|| dir.validate(), &mut report);
                unsafe { KillTimer(Some(hwnd), TIMER) }.map_err(error)?;
                assert_eq!(unsafe { GetFocus() }, focus);
                assert!(unsafe { GetCapture() }.is_invalid());
                let Some(original::Pick::Shell(selected)) = pick? else {
                    return Err(format!("round {round}: expected refresh"));
                };
                assert_eq!(selected.verb.as_deref(), Some("refresh"));
                assert_eq!(selected.offset, native.offset(row.id)?);
                selected.verify(&native)?;
                assert_eq!(report.count, 0);
            }
            println!("refresh selections=54 invocations=0");
            Ok(())
        })
    })
}
