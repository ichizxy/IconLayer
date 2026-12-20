//! Revisit a static page in a single native tracking loop. Detached pages
//! can report stale handles, so record the leaf IDs without probing handles.
use super::*;
use crate::menu::{mirror, presenter::Row};

const TIMER: usize = 0x7abb;
const KEYS: &[VIRTUAL_KEY] = &[
    VK_DOWN, VK_RIGHT, VK_LEFT, VK_DOWN, VK_RIGHT, VK_LEFT, VK_UP, VK_RIGHT, VK_RETURN,
];

thread_local! {
    static STEP: Cell<Option<usize>> = const { Cell::new(None) };
    static VISITS: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn observe(w: WPARAM, l: LPARAM) {
    if STEP.get().is_none() || l.0 == 0 || (w.0 >> 16) as u32 & MF_POPUP.0 != 0 {
        return;
    }
    VISITS.with_borrow_mut(|ids| {
        let id = w.0 as u16;
        if ids.last() != Some(&id) {
            ids.push(id);
        }
    });
}

unsafe extern "system" fn tick(hwnd: HWND, _: u32, _: usize, _: u32) {
    let Some(step) = STEP.get() else { return };
    STEP.set(Some(step + 1));
    if let Some(key) = KEYS.get(step) {
        if unsafe { PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(key.0 as _), LPARAM(1)) }.is_ok() {
            return;
        }
    } else if step < KEYS.len() + 25 {
        return;
    }
    let _ = unsafe { EndMenu() };
}

fn group(label: &str, command: usize) -> Row {
    Row {
        label: label.into(),
        enabled: true,
        folder: true,
        children: vec![Row {
            label: format!("Leaf {command}"),
            enabled: true,
            command: Some(command),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
#[ignore = "synthetic native popups on an owned non-input desktop; selection only"]
fn private_reopen_static_group() -> AppResult<()> {
    crate::check::menus::private(|| {
        with_owner("mirror-reopen", |hwnd| {
            let rows = [group("Tools", 101), group("Other", 202)];
            let focus = unsafe { GetFocus() };
            for round in 1..=10 {
                VISITS.with_borrow_mut(Vec::clear);
                STEP.set(Some(0));
                assert_ne!(unsafe { SetTimer(Some(hwnd), TIMER, 60, Some(tick)) }, 0);
                let pick = mirror::show(hwnd, POINT { x: 60, y: 50 }, &rows, &|_| {
                    Err("unexpected lazy page".into())
                });
                STEP.set(None);
                unsafe { KillTimer(Some(hwnd), TIMER) }.map_err(error)?;
                let visits = VISITS.take();
                println!("round={round} visits={visits:?} token={pick:?} invocations=0");
                assert_eq!(unsafe { GetFocus() }, focus);
                assert!(unsafe { GetCapture() }.is_invalid());
                assert_eq!(visits, [1, 2, 1]);
                assert_eq!(pick?, Some(101));
            }
            Ok(())
        })
    })
}
