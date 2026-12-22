//! Exercise the real editor on an input-isolated desktop. All events are
//! addressed to its own HWNDs. No shell provider or user file is involved.
use super::*;
use windows::core::PWSTR;

// TreeView's in-place EDIT can leave a text-service thread attached to
// the desktop after the STA exits. Keep the full edit session in one worker.
fn edit_session(scenarios: fn(HWND) -> AppResult<()>) -> AppResult<()> {
    crate::check::menus::process::private_test(|| with_owner(scenarios))
}

#[test]
fn private_tree_editor() -> AppResult<()> {
    edit_session(organize)
}

#[test]
fn private_filtered_move_reveals_the_destination_and_keeps_the_caret() -> AppResult<()> {
    edit_session(|owner| {
        let d = dialog(
            owner,
            &Preferences {
                menu_organization: true,
                ..Default::default()
            },
            layout::rect(0, 0, 1440, 1000),
        )?;
        let tree = child(d.hwnd, TREE);
        let search = child(d.hwnd, SEARCH);
        click(child(d.hwnd, GROUP));
        unsafe { SetWindowTextW(search, w!("复制文件地址")) }.map_err(error)?;
        assert_eq!(send(tree, TVM_GETCOUNT, 0, 0), 1);
        select(&d, "copy");
        choose(&d, MOVE, &[VK_UP]);
        assert_eq!(unsafe { GetWindowTextLengthW(search) }, 0);
        assert_eq!(parent(&d, "copy"), handle(&d, "火绒"));
        assert_eq!(unsafe { GetFocus() }, tree);
        assert_eq!(
            send(tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0),
            handle(&d, "copy")
        );

        toggle(&d, "copy");
        toggle(&d, "火绒");
        let before = d.draft.borrow().hidden.clone();
        // A programmatic check cannot overwrite a masked child's preference.
        let check = TVITEMW {
            mask: TVIF_STATE,
            hItem: HTREEITEM(handle(&d, "copy")),
            stateMask: TVIS_STATEIMAGEMASK,
            state: TREE_VIEW_ITEM_STATE_FLAGS(2 << 12),
            ..Default::default()
        };
        send(tree, TVM_SETITEMW, 0, (&raw const check) as isize);
        assert_eq!(d.draft.borrow().hidden, before);
        assert!(!shown(&d, "copy"));
        toggle(&d, "火绒");
        assert!(!shown(&d, "copy") && shown(&d, "scan"));
        click(child(d.hwnd, CANCEL));
        assert_eq!(d.run(owner)?, None);
        Ok(())
    })
}

#[test]
fn private_management_history_is_fixed() -> AppResult<()> {
    use crate::settings::{MenuOrigin, MenuScope::Desktop, Session};
    private_session(|owner| {
        let [(legacy, file, layout), _] = desktop_settings::catalog::identity::history_keys();
        let root = crate::fixture::fresh_dir("history-tree")?;
        let dir = root.join("IconLayer");
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let old = format!(
            "IconLayer 1\nmode day\nsize system\nbadges true\ncheckboxes true\nhide desktop {legacy}\nmenu desktop\ng0001 常用\n{legacy}\nend\nend\n"
        );
        std::fs::write(dir.join("settings.txt"), old).map_err(|e| e.to_string())?;
        let session = Session::fixture(root.clone());
        let mut managed = entry(Desktop, &layout, "撤销布局", &["桌面管理"]);
        managed.origin = MenuOrigin::Management;
        let operation = entry(Desktop, &file, "撤销复制", &[]);
        let directory = session.in_menu(|| {
            crate::settings::menu_scope(Desktop);
            for e in [&managed, &operation, &managed] {
                crate::settings::observe_menu(std::slice::from_ref(e));
            }
            crate::settings::catalog::directory(&session.catalog)
        });
        let d = super::super::open(
            owner,
            &session.current(),
            directory,
            Placement::on(144, layout::rect(0, 0, 1440, 1000), None)?,
        )?;
        assert!(checked(d.hwnd, MENUS));
        assert_eq!(parent(&d, &file), handle(&d, "常用"));
        assert_eq!(parent(&d, &layout), 0);
        assert!(!shown(&d, &file) && !shown(&d, &layout));
        select(&d, &file);
        assert!(unsafe { IsWindowEnabled(child(d.hwnd, MOVE)) }.as_bool());
        select(&d, &layout);
        assert!(!unsafe { IsWindowEnabled(child(d.hwnd, MOVE)) }.as_bool());
        toggle(&d, &layout);
        capture(d.hwnd, "history-fixed")?;
        assert_eq!(d.draft.borrow().hidden, [(Desktop, file.clone())].into());
        assert!(shown(&d, &layout));
        assert!(!shown(&d, &file), "file history was changed");
        click(child(d.hwnd, SAVE));
        let saved = d.run(owner)?.ok_or("未保存管理命令的显隐")?;
        session.commit(saved.clone())?;
        assert_eq!(Session::fixture(root).current(), saved);
        println!(
            "v1 hide applied to both; layout fixed and independently shown; file placement preserved on reopen"
        );
        Ok(())
    })
}

#[test]
fn private_collect_native_leaf() -> AppResult<()> {
    use crate::settings::{MenuOrigin, MenuScope::Folder};
    edit_session(|owner| {
        let mut leaf = entry(Folder, "unpack", "解压到此处", &["压缩工具"]);
        leaf.origin = MenuOrigin::Leaf(vec!["archive".into()]);
        let d = super::super::open(
            owner,
            &Preferences {
                menu_organization: true,
                ..Default::default()
            },
            Directory {
                initial: Some(Folder),
                entries: vec![
                    entry(Folder, "archive", "压缩工具", &[]),
                    leaf,
                    entry(Folder, "dynamic", "更多格式", &["压缩工具"]),
                    entry(Folder, "scan", "扫描文件", &[]),
                ],
                observed: [Folder].into(),
                unknown: Default::default(),
            },
            Placement::on(144, layout::rect(0, 0, 1440, 1000), None)?,
        )?;
        let tree = child(d.hwnd, TREE);
        let ctrl = |id| child(d.hwnd, id);
        choose(&d, ADD_ITEM, &[VK_DOWN]);
        rename(&d, "常用")?;
        send(
            tree,
            TVM_EXPAND,
            TVE_EXPAND.0 as usize,
            handle(&d, "archive"),
        );
        select(&d, "dynamic");
        assert!(!unsafe { IsWindowEnabled(ctrl(MOVE)) }.as_bool());
        select(&d, "unpack");
        assert!(unsafe { IsWindowEnabled(ctrl(MOVE)) }.as_bool());
        drag(&d, "unpack", "常用", 50, false)?;
        assert_eq!(parent(&d, "unpack"), handle(&d, "常用"));
        assert_eq!(parent(&d, "dynamic"), handle(&d, "archive"));
        assert_eq!(send(tree, TVM_GETCOUNT, 0, 0), 5);
        capture(d.hwnd, "collected-leaf")?;
        toggle(&d, "unpack");
        assert!(!shown(&d, "unpack"));
        drag(&d, "unpack", "archive", 50, false)?;
        assert_eq!(parent(&d, "unpack"), handle(&d, "archive"));
        assert!(!shown(&d, "unpack"));
        toggle(&d, "unpack");
        choose(&d, MOVE, &[VK_UP]);
        assert_eq!(parent(&d, "unpack"), handle(&d, "常用"));
        choose(&d, MOVE, &[VK_DOWN]);
        assert_eq!(parent(&d, "unpack"), handle(&d, "archive"));
        choose(&d, MOVE, &[VK_UP]);
        choose(&d, MORE, &[VK_UP, VK_UP]); // Ctrl+Left action
        assert_eq!(parent(&d, "unpack"), handle(&d, "archive"));
        choose(&d, MOVE, &[VK_UP]);
        drive(&d, Modal::Confirm, || choose(&d, MORE, &[VK_UP]))?; // reset
        assert_eq!(parent(&d, "unpack"), handle(&d, "archive"));
        assert_eq!(send(tree, TVM_GETCOUNT, 0, 0), 4);
        click(ctrl(SAVE));
        assert_eq!(
            d.run(owner)?,
            Some(Preferences {
                menu_organization: true,
                ..Default::default()
            })
        );
        println!(
            "leaf: drag in/back, toggle, Move to in/back, move out, reset; fixed sibling retained"
        );
        Ok(())
    })
}

fn dialog(owner: HWND, prefs: &Preferences, work: RECT) -> AppResult<Box<Dialog>> {
    use MenuScope::*;
    let entries = vec![
        entry(Folder, "k123456789abcdef0", "打开", &[]),
        entry(Folder, "unlock", "使用火绒安全解除占用", &[]),
        entry(Folder, "copy", "复制文件地址", &[]),
        entry(Folder, "scan", "使用火绒安全杀毒", &[]),
        entry(Folder, "new", "新建", &[]),
        entry(Folder, "txt", "文本文档", &["新建"]),
        entry(Folder, "pin", "固定到快速访问", &[]),
        entry(File, "copy", "复制文件地址", &[]),
    ];
    super::super::open(
        owner,
        prefs,
        Directory {
            initial: Some(Folder),
            entries,
            observed: [Folder, File].into(),
            unknown: Default::default(),
        },
        Placement::on(144, work, None)?,
    )
}

fn handle(d: &Dialog, key: &str) -> isize {
    let view = d.view.borrow();
    let i = view
        .model
        .rows()
        .iter()
        .position(|r| r.key == key || r.label == key)
        .unwrap();
    let h = view.handles[i];
    assert_ne!(h, 0);
    h
}

fn select(d: &Dialog, key: &str) {
    let tree = child(d.hwnd, TREE);
    let h = handle(d, key);
    unsafe {
        let _ = SetFocus(Some(tree));
    }
    send(tree, TVM_SELECTITEM, TVGN_CARET as usize, h);
    send(tree, TVM_ENSUREVISIBLE, 0, h);
}

fn shown(d: &Dialog, key: &str) -> bool {
    // Query only the state image, independently of caret/highlight bits.
    let mut item = TVITEMW {
        mask: TVIF_STATE,
        hItem: HTREEITEM(handle(d, key)),
        stateMask: TVIS_STATEIMAGEMASK,
        ..Default::default()
    };
    assert_ne!(
        send(
            child(d.hwnd, TREE),
            TVM_GETITEMW,
            0,
            (&raw mut item) as isize
        ),
        0
    );
    item.state.0 & TVIS_STATEIMAGEMASK.0 == 2 << 12
}

fn toggle(d: &Dialog, key: &str) {
    select(d, key);
    let tree = child(d.hwnd, TREE);
    send(tree, WM_KEYDOWN, VK_SPACE.0 as usize, 0);
    send(tree, WM_KEYUP, VK_SPACE.0 as usize, 0);
}

fn key(d: &Dialog, key: VIRTUAL_KEY) {
    let msg = MSG {
        hwnd: unsafe { GetFocus() },
        message: WM_KEYDOWN,
        wParam: WPARAM(key.0 as usize),
        ..Default::default()
    };
    assert!(d.shortcut(&msg));
}

fn rename(d: &Dialog, name: &str) -> AppResult<()> {
    let tree = child(d.hwnd, TREE);
    let edit = HWND(send(tree, TVM_GETEDITCONTROL, 0, 0) as _);
    if edit.is_invalid() {
        return Err("未进入原生树内重命名".into());
    }
    unsafe { SetWindowTextW(edit, &HSTRING::from(name)) }.map_err(error)?;
    key(d, VK_RETURN);
    let mut text = [0; 128];
    let mut info = TVITEMW {
        mask: TVIF_TEXT,
        hItem: HTREEITEM(send(tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0)),
        pszText: PWSTR(text.as_mut_ptr()),
        cchTextMax: text.len() as i32,
        ..Default::default()
    };
    send(tree, TVM_GETITEMW, 0, (&raw mut info) as isize);
    assert_eq!(
        String::from_utf16_lossy(&text)
            .trim_end_matches('\0')
            .trim(),
        name
    );
    Ok(())
}

fn drag(d: &Dialog, from: &str, to: &str, fraction: i32, cancel: bool) -> AppResult<()> {
    let tree = child(d.hwnd, TREE);
    let at = |key: &str, fraction: i32| -> AppResult<POINT> {
        let r =
            drag::item_rect(tree, handle(d, key)).ok_or_else(|| format!("行不在视图中：{key}"))?;
        Ok(POINT {
            x: r.left + 10,
            y: r.top + (r.bottom - r.top) * fraction / 100,
        })
    };
    let pack = |p: POINT| LPARAM(((p.y << 16) | p.x) as isize);
    let first = at(from, 50)?;
    let mut last = at(to, fraction)?;
    unsafe {
        // TreeView pumps mouse messages during drag detection. Queue a
        // terminating up as well so a missing drag can never block the test.
        for (msg, wp, p) in [
            (WM_LBUTTONDOWN, 1, first),
            (WM_MOUSEMOVE, 1, last),
            (WM_LBUTTONUP, 0, last),
        ] {
            PostMessageW(Some(tree), msg, WPARAM(wp), pack(p)).map_err(error)?;
        }
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, Some(tree), WM_MOUSEFIRST, WM_MOUSELAST, PM_REMOVE).as_bool() {
            if msg.message == WM_LBUTTONDOWN {
                DispatchMessageW(&msg);
            }
        }
        if GetCapture() != d.hwnd {
            return Err(format!("拖动未捕获：{from} → {to}"));
        }
        MapWindowPoints(Some(tree), Some(d.hwnd), std::slice::from_mut(&mut last));
        send(d.hwnd, WM_MOUSEMOVE, 1, pack(last).0);
        if cancel {
            assert_eq!(
                send(tree, TVM_GETNEXTITEM, TVGN_DROPHILITE as usize, 0),
                handle(d, to)
            );
            capture(d.hwnd, "drop-target")?;
            key(d, VK_ESCAPE);
        } else {
            send(d.hwnd, WM_LBUTTONUP, 0, pack(last).0);
        }
        assert_ne!(GetCapture(), d.hwnd);
        assert_eq!(send(tree, TVM_GETNEXTITEM, TVGN_DROPHILITE as usize, 0), 0);
    }
    Ok(())
}

fn parent(d: &Dialog, key: &str) -> isize {
    send(
        child(d.hwnd, TREE),
        TVM_GETNEXTITEM,
        TVGN_PARENT as usize,
        handle(d, key),
    )
}

thread_local! {
    static MENU_KEYS: RefCell<std::collections::VecDeque<VIRTUAL_KEY>> = RefCell::default();
}

// TrackPopupMenu runs its own pump. Drive only the privately owned HWND,
// with a bounded sequence and EndMenu for a missed selection.
unsafe extern "system" fn drive_menu(owner: HWND, _: u32, _: usize, _: u32) {
    unsafe {
        if let Some(key) = MENU_KEYS.with_borrow_mut(|q| q.pop_front()) {
            let _ = PostMessageW(Some(owner), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(1));
        } else {
            let _ = EndMenu();
        }
    }
}

fn choose(d: &Dialog, id: i32, keys: &[VIRTUAL_KEY]) {
    MENU_KEYS.replace(keys.iter().copied().chain([VK_RETURN]).collect());
    unsafe {
        assert!(
            IsWindowEnabled(child(d.hwnd, id)).as_bool(),
            "未启用操作：{id}"
        );
        let timer = SetTimer(Some(d.hwnd), 42, 30, Some(drive_menu));
        assert_ne!(timer, 0);
        if id == TREE {
            let tree = child(d.hwnd, TREE);
            send(tree, WM_CONTEXTMENU, tree.0 as usize, -1);
        } else {
            click(child(d.hwnd, id));
        }
        let _ = KillTimer(Some(d.hwnd), timer);
        assert!(
            MENU_KEYS.with_borrow(|q| q.is_empty()),
            "菜单没有消费键序列：{id}"
        );
    }
}

fn organize(owner: HWND) -> AppResult<()> {
    let work = layout::rect(0, 0, 1440, 1000);
    let current = Preferences {
        menu_organization: true,
        ..Default::default()
    };
    let d = dialog(owner, &current, work)?;
    let ctrl = |id| child(d.hwnd, id);
    let tree = ctrl(TREE);
    assert!(checked(d.hwnd, MENUS));
    assert_eq!(d.scope(), MenuScope::Folder);
    capture(d.hwnd, "before-144")?;
    click(ctrl(GROUP));
    assert_eq!(parent(&d, "unlock"), handle(&d, "火绒"));
    assert_eq!(parent(&d, "scan"), handle(&d, "火绒"));
    capture(d.hwnd, "grouped-144")?;
    toggle(&d, "scan");
    select(&d, "火绒");
    choose(&d, TREE, &[VK_DOWN]);
    assert!(!shown(&d, "unlock") && !shown(&d, "scan"));
    capture(d.hwnd, "hidden-144")?;
    toggle(&d, "火绒");
    assert!(shown(&d, "unlock") && !shown(&d, "scan"));
    println!(
        "one click: both 火绒 actions grouped; parent masks and restores per-child visibility"
    );
    choose(&d, ADD_ITEM, &[VK_DOWN]);
    capture(d.hwnd, "naming")?;
    rename(&d, "常用")?;
    select(&d, "常用");
    key(&d, VK_F2);
    rename(&d, "工具箱")?;
    key(&d, VK_F2);
    key(&d, VK_ESCAPE);
    assert_eq!(d.answer.get(), None);
    println!("native TreeView edit: create, Enter, F2, Esc");
    drag(&d, "new", "工具箱", 50, true)?;
    assert_eq!(parent(&d, "new"), 0);
    drag(&d, "new", "工具箱", 50, false)?;
    assert_eq!(parent(&d, "new"), handle(&d, "工具箱"));
    assert_eq!(parent(&d, "txt"), handle(&d, "new"));
    drag(&d, "copy", "工具箱", 50, false)?;
    drag(&d, "工具箱", "火绒", 50, false)?;
    assert_eq!(parent(&d, "工具箱"), handle(&d, "火绒"));
    drag(&d, "工具箱", "打开", 10, false)?;
    assert_eq!(
        send(tree, TVM_GETNEXTITEM, TVGN_ROOT as usize, 0),
        handle(&d, "工具箱")
    );
    select(&d, "txt");
    assert!(!unsafe { IsWindowEnabled(ctrl(MOVE)) }.as_bool());
    key(&d, VK_F2);
    assert_eq!(send(tree, TVM_GETEDITCONTROL, 0, 0), 0);
    capture(d.hwnd, "organized-144")?;
    println!(
        "captured mouse: Esc, intact native submenu, command, folder nesting and root reorder"
    );
    click(ctrl(SAVE));
    let saved = d.run(owner)?.ok_or("未保存菜单树")?;
    assert_ne!(saved, current);
    drop(d);
    let d = dialog(owner, &saved, layout::rect(0, 0, 600, 590))?;
    let ctrl = |id| child(d.hwnd, id);
    assert_eq!(parent(&d, "new"), handle(&d, "工具箱"));
    assert!(!shown(&d, "scan"));
    capture(d.hwnd, "compact-144")?;
    unsafe { SetWindowTextW(ctrl(SEARCH), w!("文本文档")) }.map_err(error)?;
    assert_eq!(send(ctrl(TREE), TVM_GETCOUNT, 0, 0), 3);
    capture(d.hwnd, "compact-search")?;
    unsafe { SetWindowTextW(ctrl(SEARCH), w!("")) }.map_err(error)?;
    for index in [1, 2] {
        send(ctrl(SCOPE), CB_SETCURSEL, index, 0);
        send(
            d.hwnd,
            WM_COMMAND,
            (CBN_SELCHANGE as usize) << 16 | SCOPE as usize,
            ctrl(SCOPE).0 as isize,
        );
        assert_eq!(
            parent(&d, "copy"),
            if index == 1 {
                0
            } else {
                handle(&d, "工具箱")
            }
        );
    }
    click(ctrl(RESET));
    assert!(shown(&d, "scan"));
    assert_eq!(parent(&d, "copy"), handle(&d, "工具箱"));
    select(&d, "copy");
    choose(&d, MOVE, &[VK_DOWN]);
    assert_eq!(parent(&d, "copy"), 0);
    choose(&d, MOVE, &[VK_UP]);
    assert_eq!(parent(&d, "copy"), handle(&d, "火绒"));
    select(&d, "火绒");
    choose(&d, MORE, &[VK_UP, VK_UP]);
    assert_eq!(parent(&d, "scan"), 0);
    assert_eq!(parent(&d, "copy"), 0);
    drive(&d, Modal::Confirm, || choose(&d, MORE, &[VK_UP]))?;
    assert!(!d.draft.borrow().has_tree(MenuScope::Folder));
    assert_eq!(parent(&d, "new"), 0);
    assert_eq!(parent(&d, "txt"), handle(&d, "new"));
    println!("native popups: move out, move into 火绒, dissolve with contents intact, reset");
    click(ctrl(GROUP));
    let grouped = d.draft.borrow().clone();
    click(ctrl(GROUP));
    assert_eq!(*d.draft.borrow(), grouped);
    assert!(unsafe { IsWindowVisible(ctrl(NOTICE)) }.as_bool());
    capture(d.hwnd, "compact-collected")?;
    click(ctrl(CANCEL));
    assert_eq!(d.run(owner)?, None);
    println!("Save, reopen, search, scope isolation, show-all without ungrouping, Cancel: ok");
    Ok(())
}

#[derive(Clone, Copy)]
enum Modal {
    Confirm,
    Cancel,
    Command,
    IconOnly,
    Alias,
    Restore,
    Shortcut,
    Folder,
}

thread_local! {
    static MODAL: Cell<Option<Modal>>=const {Cell::new(None)};
    static RESULT: RefCell<AppResult<()>>=const {RefCell::new(Ok(()))};
}

// Address only the modal HWND owned by the private settings fixture.
unsafe extern "system" fn modal_timer(owner: HWND, _: u32, _: usize, _: u32) {
    unsafe {
        let Ok(h) = GetWindow(owner, GW_ENABLEDPOPUP) else {
            return;
        };
        if h == owner || !IsWindowVisible(h).as_bool() {
            return;
        }
        let Some(step) = MODAL.take() else {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            return;
        };
        let result = (|| -> AppResult<()> {
            let put = |id, value: &str| {
                SetWindowTextW(child(h, id), &HSTRING::from(value)).map_err(error)
            };
            match step {
                Modal::Command | Modal::Shortcut => {
                    item::fill_target(h, false, Some(r"C:\Private fixture\tool.exe"))?;
                    if GetWindowTextLengthW(child(h, 10)) != 4 {
                        return Err("应用名称未自动填充".into());
                    }
                    put(10, "我的工具")?;
                    item::fill_target(h, false, Some(r"C:\Private fixture\example.exe"))?;
                    item::fill_target(h, false, None)?;
                    if GetWindowTextLengthW(child(h, 10)) != 4 {
                        return Err("覆盖用户填写的名称".into());
                    }
                    if matches!(step, Modal::Command) {
                        put(12, r#"--note "%1 & literal""#)?;
                        capture(h, "command-editor")?;
                    }
                }
                Modal::Folder => item::fill_target(h, true, Some(r"C:\Private fixture\工具.v1"))?,
                Modal::IconOnly => {
                    if GetWindowTextLengthW(child(h, 10)) != 0 {
                        return Err("自动填入动态标题".into());
                    }
                    send(child(h, 13), CB_SETCURSEL, 1, 0);
                }
                Modal::Alias => put(10, "打开工具")?,
                Modal::Restore => click(child(h, 14)),
                _ => {}
            }
            Ok(())
        })();
        let _ = RESULT.replace(result);
        click(child(
            h,
            if matches!(step, Modal::Cancel) {
                CANCEL
            } else {
                SAVE
            },
        ));
    }
}

fn drive(d: &Dialog, step: Modal, run: impl FnOnce()) -> AppResult<()> {
    MODAL.set(Some(step));
    unsafe {
        let timer = SetTimer(Some(d.hwnd), 43, 40, Some(modal_timer));
        assert_ne!(timer, 0);
        run();
        let _ = KillTimer(Some(d.hwnd), timer);
    }
    assert!(MODAL.take().is_none(), "未打开对话框");
    RESULT.replace(Ok(()))
}

#[test]
fn private_menu_items() -> AppResult<()> {
    use desktop_settings::{MenuIcon, UserAction};
    edit_session(|owner| {
        let scope = MenuScope::Folder;
        let mut prefs = Preferences {
            menu_organization: true,
            ..Default::default()
        };
        prefs.hidden.insert((MenuScope::File, "copy".into()));
        let d = dialog(owner, &prefs, layout::rect(0, 0, 1440, 1000))?;
        select(&d, "打开");
        drive(&d, Modal::IconOnly, || key(&d, VK_F2))?;
        assert_eq!(d.draft.borrow().menu_name(scope, "k123456789abcdef0"), None);
        assert_eq!(
            d.draft.borrow().menu_icon(scope, "k123456789abcdef0"),
            Some(MenuIcon::Star)
        );
        drive(&d, Modal::Alias, || key(&d, VK_F2))?;
        assert_eq!(handle(&d, "打开工具"), handle(&d, "k123456789abcdef0"));
        drive(&d, Modal::Restore, || key(&d, VK_F2))?;
        assert_eq!(*d.draft.borrow(), prefs);
        drive(&d, Modal::Command, || choose(&d, ADD_ITEM, &[VK_UP]))?;
        let selected = || {
            d.view.borrow().model.rows()[d.selected().unwrap()]
                .key
                .clone()
        };
        let command = selected();
        assert_eq!(
            d.draft.borrow().user_action(scope, &command),
            Some(&UserAction::Command {
                target: r"C:\Private fixture\example.exe".into(),
                args: r#"--note "%1 & literal""#.into()
            })
        );
        let before = d.draft.borrow().clone();
        drive(&d, Modal::Cancel, || key(&d, VK_F2))?;
        assert_eq!(*d.draft.borrow(), before);
        choose(&d, ADD_ITEM, &[VK_DOWN, VK_DOWN]);
        let separator = selected();
        assert_eq!(
            d.draft.borrow().user_action(scope, &separator),
            Some(&UserAction::Separator)
        );
        key(&d, VK_DELETE);
        assert!(d.draft.borrow().user_action(scope, &separator).is_none());
        drive(&d, Modal::Shortcut, || choose(&d, ADD_ITEM, &[VK_DOWN; 3]))?;
        assert!(matches!(
            d.draft.borrow().user_action(scope, &selected()),
            Some(UserAction::Application(_))
        ));
        drive(&d, Modal::Folder, || choose(&d, ADD_ITEM, &[VK_UP; 2]))?;
        assert!(matches!(
            d.draft.borrow().user_action(scope, &selected()),
            Some(UserAction::Folder(_))
        ));
        assert_eq!(
            d.draft.borrow().menu_name(scope, &selected()),
            Some("工具.v1")
        );
        let before = d.draft.borrow().clone();
        drive(&d, Modal::Cancel, || choose(&d, MORE, &[VK_UP]))?;
        assert_eq!(*d.draft.borrow(), before);
        drive(&d, Modal::Confirm, || choose(&d, MORE, &[VK_UP]))?;
        assert_eq!(*d.draft.borrow(), prefs);
        click(child(d.hwnd, CANCEL));
        assert_eq!(d.run(owner)?, None);
        Ok(())
    })
}
