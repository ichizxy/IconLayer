//! Drive only this child process's HWND on a private, non-input desktop.
use super::*;
use crate::{
    menu::{self, probe},
    shell::error,
};
use windows::{
    Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::Input::KeyboardAndMouse::*,
    },
    core::w,
};

unsafe extern "system" fn owner(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    probe::message(hwnd, msg, w, l);
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

#[test]
fn choose_cancel_and_expire_without_dispatch() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::process::private_test(|| unsafe {
        assert!(crate::session::isolated());
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(None).map_err(error)?.into(),
            lpszClassName: w!("RustIconLayer.ContainerMenuTest"),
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
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        let _ = SetFocus(Some(hwnd));
        let result = exercise(hwnd);
        DestroyWindow(hwnd).map_err(error)?;
        UnregisterClassW(class.lpszClassName, Some(class.hInstance)).map_err(error)?;
        result
    })
}

fn exercise(owner: HWND) -> AppResult<()> {
    let out = crate::fixture::fresh_dir("shelf-choices")?;
    println!("output={}", out.display());
    let mut ws = Workspace::default();
    let id = ws.create(Layout::Grid, "设计 & 参考", placement())?;
    let first = ws.panel(id).unwrap().active;
    ws.add_tab(id, "进行中")?;
    let dock = ws.create(Layout::Dock, "常用", placement())?;
    let hidden = ws.panel_mut(dock).unwrap();
    hidden.style.transparency = 100;
    hidden.collapsed = true;
    hidden.locked = true;
    let target = hidden.active;
    let snapshot = ws.clone();
    let dir = crate::snapshot::Bound::item("mock".into(), None);
    let history = History {
        undo: true,
        redo: false,
    };
    let at = POINT { x: 64, y: 64 };
    let panel = Scope::Panel(id);
    let collect = Scope::Collect {
        allow_release: true,
    };
    for mode in Mode::ALL {
        let show = |scope, valid: &dyn Fn() -> AppResult<()>| {
            choose(owner, at, mode, &ws, scope, history, valid)
        };
        for (scope, name, path, want) in [
            (panel, "map", [6, 0], Map(ws.panel(id).unwrap().active)),
            (panel, "panel", [7, 1], Convert(id, Layout::List)),
            (panel, "columns", [7, 2], Convert(id, Layout::Columns)),
            (panel, "details", [7, 3], Convert(id, Layout::Details)),
            (panel, "vertical", [7, 5], Dock { id, vertical: true }),
            (
                panel,
                "sort",
                [8, 2],
                SortPage(
                    ws.panel(id).unwrap().active,
                    Some(icon_kernel::command::Sort::Name),
                ),
            ),
            (Scope::Manage, "manage", [1, 0], Activate(target)),
            (collect, "collect", [0, 0], Collect(first)),
        ] {
            let png = out.join(format!("{name}-{}", mode.name()));
            let selected = if crate::menu::presenter::Style::for_mode(mode).is_none() {
                probe::grouped::drive(owner, &path, &png, || show(scope, &|| Ok(())))?
            } else {
                let menu = Menu::build(&ws, scope, history)?;
                let req = menu::Request {
                    owner,
                    at,
                    mode,
                    items: &[],
                    dir: &dir,
                    layer: true,
                    keys: Default::default(),
                };
                let choice =
                    presenter::management::grouped(&req, &menu.rows, &path, &png, &|_| {
                        Err("不应载入外部菜单".into())
                    })?;
                choice.map(|i| menu.resolve(i)).transpose()?
            };
            assert_eq!(selected, Some(want));
            println!("mode={mode:?} scope={scope:?} selected={selected:?}");
        }

        let pick = |name: &str, cancel: bool, valid: &dyn Fn() -> AppResult<()>| {
            if crate::menu::presenter::Style::for_mode(mode).is_none() {
                let path: &[usize] = if cancel { &[] } else { &[0] };
                probe::grouped::drive(owner, path, &out.join(name), || show(panel, valid))
            } else {
                let keys: &[_] = if cancel {
                    &[VK_ESCAPE]
                } else {
                    &[VK_HOME, VK_RETURN]
                };
                for key in keys {
                    unsafe {
                        PostMessageW(Some(owner), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(1))
                    }
                    .map_err(error)?;
                }
                show(panel, valid)
            }
        };
        assert_eq!(pick("edit", false, &|| Ok(()))?, Some(Edit(id)));
        assert_eq!(pick("cancel", true, &|| Ok(()))?, None);
        let calls = std::cell::Cell::new(0);
        let expire = || {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                Err("会话已更新".into())
            } else {
                Ok(())
            }
        };
        assert_eq!(pick("expire", false, &expire), Err("会话已更新".into()));
        println!("mode={mode:?} edit=pass cancel=pass stale=blocked");
    }
    assert_eq!(snapshot, ws);
    Ok(())
}
