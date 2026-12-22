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
    static VIEW: Cell<Option<HWND>> = const { Cell::new(None) };
    static BRIDGED: Cell<bool> = const { Cell::new(false) };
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
    if step == 0
        && let Some(view) = VIEW.get()
    {
        use windows::Win32::System::Threading::GetCurrentThreadId;
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as _,
            ..Default::default()
        };
        BRIDGED.set(unsafe {
            GetGUIThreadInfo(GetCurrentThreadId(), &mut gui).is_ok()
                && gui.hwndMenuOwner == view
                && IsChild(hwnd, view).as_bool()
                && browser_available(view)
        });
    }
    if let Some(key) = KEYS.get(step) {
        if unsafe { PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(key.0 as _), LPARAM(1)) }.is_ok() {
            return;
        }
    } else if step < KEYS.len() + 25 {
        return;
    }
    let _ = unsafe { EndMenu() };
}

fn browser_available(view: HWND) -> bool {
    use crate::menu::original::owner::CWM_GETISHELLBROWSER;
    // Local synchronous query only. Never dereference or release the reply.
    unsafe { SendMessageW(view, CWM_GETISHELLBROWSER, None, None) }.0 != 0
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

#[test]
#[ignore = "same-STA desktop view and inert grouped commands on a private non-input desktop"]
fn private_local_view_reopen_static_group() -> AppResult<()> {
    crate::check::menus::private(|| {
        with_owner("mirror-local-view", |hwnd| {
            let view = shell::view::View::desktop(hwnd)?;
            let (popup, _browser) = view
                .desktop_popup_owner(hwnd)?
                .ok_or("缺少桌面浏览器服务")?;
            let before = browser_available(popup);
            let (mut native, counts) = menu()?;
            native.desktop = Some(original::Desktop::Local(view));
            let dir = Bound::directory(std::path::Path::new(&shell::desktop_directory(false)?))?;
            let req = Request {
                owner: hwnd,
                items: &[],
                at: POINT { x: 60, y: 50 },
                mode: Mode::Native,
                ..request(&dir)
            };
            let policy = files::Policy::shell(Arrangement::default());
            let mut catalog = Catalog::session(&req, &native, &policy)?;
            let token = |offset| {
                catalog
                    .choices
                    .iter()
                    .position(|c| matches!(c, Choice::Native { offset: id, .. } if *id == offset))
                    .ok_or("缺少替身命令")
            };
            let selected = token(1)?;
            catalog.rows = vec![group("Tools", selected), group("Other", token(0)?)];
            let messages = || (counts.root.get(), counts.branch.get(), counts.closed.get());
            let before_messages = messages();
            let focus = unsafe { GetFocus() };
            let validate = || dir.validate();
            VIEW.set(Some(popup));
            STEP.set(Some(0));
            assert_ne!(unsafe { SetTimer(Some(hwnd), TIMER, 60, Some(tick)) }, 0);
            let pick = req.present(
                &mut catalog,
                &native,
                &policy,
                &validate,
                &|| validate().map_err(String::from),
                &mut Report::default(),
            );
            STEP.set(None);
            VIEW.set(None);
            unsafe { KillTimer(Some(hwnd), TIMER) }.map_err(error)?;
            assert!(BRIDGED.get());
            assert_eq!(browser_available(popup), before);
            assert_eq!(unsafe { GetFocus() }, focus);
            assert!(unsafe { GetCapture() }.is_invalid());
            assert_eq!(messages(), before_messages);
            assert_eq!(VISITS.take(), [1, 2, 1]);
            assert_eq!(pick?, Some(selected));
            let original::Pick::Shell(command) = catalog.finish(&native, selected)? else {
                return Err("未解析到原始命令".into());
            };
            assert_eq!(command.offset, 1);
            command.verify(&native)?;
            assert_eq!(counts.calls.get(), 0);
            Ok(())
        })
    })
}
