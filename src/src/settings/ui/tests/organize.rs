//! Exercise the real editor on an input-isolated desktop. All events are
//! addressed to its own HWNDs. No shell provider or user file is involved.
use super::*;
use windows::core::PWSTR;

#[test]
fn private_tree_editor() -> AppResult<()> {
    private_session(organize)
}

fn dialog(owner: HWND, prefs: &Preferences, work: RECT) -> AppResult<Box<Dialog>> {
    use MenuScope::*;
    let entries = vec![
        entry(Folder, "open", "打开", &[]),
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
    let h = d
        .rows
        .borrow()
        .iter()
        .find(|r| r.key == key || r.label == key)
        .unwrap()
        .handle;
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
    send(
        child(d.hwnd, TREE),
        TVM_GETITEMSTATE,
        handle(d, key) as usize,
        TVIS_STATEIMAGEMASK.0 as isize,
    ) == 2 << 12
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
    let current = Preferences::default();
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
    click(ctrl(NEW_FOLDER));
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
    drag(&d, "工具箱", "open", 10, false)?;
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
    choose(&d, MORE, &[VK_UP]);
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
