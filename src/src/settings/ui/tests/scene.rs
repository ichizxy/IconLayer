//! Assert through the private editor's native controls only, not
//! the draft, so wrong initial focus, scope or checkbox state cannot pass.
use super::*;
use windows::core::PWSTR;

#[derive(Clone, Copy, Debug)]
pub(crate) enum EditorCase {
    Fresh,
    Hide,
    Unknown,
    Restore,
    Collect,
    HideGroup,
    ShowGroup,
}

fn find(tree: HWND, keyword: &str) -> AppResult<isize> {
    let mut item = send(tree, TVM_GETNEXTITEM, TVGN_ROOT as usize, 0);
    while item != 0 {
        let mut label = [0; 512];
        let mut info = TVITEMW {
            mask: TVIF_TEXT,
            hItem: HTREEITEM(item),
            pszText: PWSTR(label.as_mut_ptr()),
            cchTextMax: label.len() as i32,
            ..Default::default()
        };
        if send(tree, TVM_GETITEMW, 0, (&raw mut info) as isize) == 0 {
            return Err("无法读取设置树".into());
        }
        if String::from_utf16_lossy(&label)
            .to_lowercase()
            .contains(keyword)
        {
            return Ok(item);
        }
        item = send(tree, TVM_GETNEXTITEM, TVGN_NEXT as usize, item);
    }
    Err(format!("未找到本机扩展 {keyword}"))
}

pub(crate) fn inspect_editor(hwnd: HWND, case: EditorCase) -> AppResult<()> {
    let ctrl = |id| child(hwnd, id);
    let click = |id| {
        send(ctrl(id), BM_CLICK, 0, 0);
    };
    let is_visible = |id| unsafe { IsWindowVisible(ctrl(id)) }.as_bool();
    let folder = MenuScope::ALL
        .iter()
        .position(|s| *s == MenuScope::Folder)
        .ok_or("文件夹场景缺失")?;
    let query = || unsafe { SetWindowTextW(ctrl(SEARCH), w!("Everything")) }.map_err(error);
    let tree = ctrl(TREE);
    if matches!(case, EditorCase::Fresh | EditorCase::Unknown) {
        if !checked(hwnd, APPEAR) {
            return Err("托盘没有默认进入外观".into());
        }
        click(MENUS);
        if !checked(hwnd, ORGANIZE) {
            click(ORGANIZE);
        }
        if matches!(case, EditorCase::Fresh) {
            if !is_visible(NOTICE) {
                return Err("未提示如何识别桌面项".into());
            }
            capture(hwnd, "desktop-initial")?;
        }
        send(ctrl(SCOPE), CB_SETCURSEL, folder, 0);
        send(
            hwnd,
            WM_COMMAND,
            (CBN_SELCHANGE as usize) << 16 | SCOPE as usize,
            ctrl(SCOPE).0 as isize,
        );
        if !is_visible(NOTICE) {
            return Err("未提示如何识别文件夹项".into());
        }
        match case {
            EditorCase::Fresh => {
                capture(hwnd, "folder-initial")?;
                query()?;
                if is_visible(TREE) || !is_visible(NOTICE) {
                    return Err("缺少搜索提示".into());
                }
                capture(hwnd, "folder-empty-search")?;
            }
            EditorCase::Unknown => {
                if !is_visible(RESTORE) {
                    return Err("未识别的扩展无法恢复".into());
                }
                capture(hwnd, "folder-reopened")?;
                click(RESTORE);
                if is_visible(RESTORE) {
                    return Err("未识别的扩展未恢复".into());
                }
            }
            _ => {}
        }
        click(CANCEL);
        return Ok(());
    }
    if !checked(hwnd, ORGANIZE) {
        click(ORGANIZE);
    }
    if !checked(hwnd, MENUS)
        || send(ctrl(SCOPE), CB_GETCURSEL, 0, 0) as usize != folder
        || !is_visible(TREE)
        || is_visible(NOTICE)
    {
        return Err("未直接定位实际文件夹菜单".into());
    }
    if matches!(
        case,
        EditorCase::Collect | EditorCase::HideGroup | EditorCase::ShowGroup
    ) {
        return inspect_group(hwnd, tree, case);
    }
    let everything = find(tree, "everything")?;
    let archive = find(tree, "7-zip")?;
    let count = send(tree, TVM_GETCOUNT, 0, 0);
    println!("case={case:?} folder_rows={count} everything=true 7-zip=true invoked=0");
    if matches!(case, EditorCase::Hide) {
        send(tree, TVM_ENSUREVISIBLE, 0, archive);
        send(tree, TVM_ENSUREVISIBLE, 0, everything);
        capture(hwnd, "folder-current")?;
    }
    query()?;
    let item = find(tree, "everything")?;
    let state = || {
        send(
            tree,
            TVM_GETITEMSTATE,
            item as usize,
            TVIS_STATEIMAGEMASK.0 as isize,
        )
    };
    let before = if matches!(case, EditorCase::Hide) {
        2 << 12
    } else {
        1 << 12
    };
    if state() != before {
        return Err("搜索出的扩展勾选状态不符".into());
    }
    if matches!(case, EditorCase::Restore) {
        capture(hwnd, "folder-identified-hidden")?;
    }
    unsafe {
        let _ = SetFocus(Some(tree));
    }
    send(tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
    send(tree, WM_KEYDOWN, VK_SPACE.0 as usize, 0);
    send(tree, WM_KEYUP, VK_SPACE.0 as usize, 0);
    if state() == before {
        return Err("扩展显示状态未改变".into());
    }
    capture(
        hwnd,
        if matches!(case, EditorCase::Hide) {
            "folder-hide"
        } else {
            "folder-restore"
        },
    )?;
    click(SAVE);
    Ok(())
}

fn inspect_group(hwnd: HWND, tree: HWND, case: EditorCase) -> AppResult<()> {
    let next = |item, relation: u32| send(tree, TVM_GETNEXTITEM, relation as usize, item);
    let query = || unsafe { SetWindowTextW(child(hwnd, SEARCH), w!("火绒")) }.map_err(error);
    let state = |item| {
        // A folder also carries TVIS_BOLD and TVIS_EXPANDED.
        send(
            tree,
            TVM_GETITEMSTATE,
            item as usize,
            TVIS_STATEIMAGEMASK.0 as isize,
        ) & TVIS_STATEIMAGEMASK.0 as isize
    };
    query()?;
    if matches!(case, EditorCase::Collect) {
        if send(tree, TVM_GETCOUNT, 0, 0) != 2 || find(tree, "解除占用")? == find(tree, "粉碎文件")?
        {
            return Err("未看到两条合成菜单样本".into());
        }
        capture(hwnd, "commands")?;
        send(child(hwnd, GROUP), BM_CLICK, 0, 0);
        query()?;
    }
    let group = find(tree, "火绒")?;
    let first = next(group, TVGN_CHILD);
    let last = next(first, TVGN_NEXT);
    if send(tree, TVM_GETCOUNT, 0, 0) != 3 || first == 0 || last == 0 || next(group, TVGN_NEXT) != 0
    {
        return Err("火绒不是唯一的分组或其原始命令缺失".into());
    }
    let visible = |on: bool| {
        [group, first, last]
            .iter()
            .all(|&item| state(item) == if on { 2 << 12 } else { 1 << 12 })
    };
    if !visible(!matches!(case, EditorCase::ShowGroup)) {
        return Err(format!(
            "{case:?} 复选框状态错误：{:?}",
            [group, first, last].map(state)
        ));
    }
    if matches!(case, EditorCase::HideGroup | EditorCase::ShowGroup) {
        unsafe {
            let _ = SetFocus(Some(tree));
        }
        send(tree, TVM_SELECTITEM, TVGN_CARET as usize, group);
        send(tree, WM_KEYDOWN, VK_SPACE.0 as usize, 0);
        send(tree, WM_KEYUP, VK_SPACE.0 as usize, 0);
        if !visible(matches!(case, EditorCase::ShowGroup)) {
            return Err("火绒组的勾选没有同步覆盖全部命令".into());
        }
    }
    println!(
        "case={case:?} editor_dpi={} folders=1 children=2 visible={}",
        unsafe { GetDpiForWindow(hwnd) },
        visible(true)
    );
    capture(hwnd, &format!("editor-{case:?}"))?;
    send(child(hwnd, SAVE), BM_CLICK, 0, 0);
    Ok(())
}
