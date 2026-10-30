use super::*;
pub(super) struct Press {
    pub id: u64,
    pub start: (i32, i32),
    pub dragged: bool,
}
pub(super) fn open(state: &State, id: u64) {
    if let Some(port) = &state.workspace {
        port.send(workspace::Action::OpenFolder(id));
    }
}
pub(super) unsafe fn menu(window: HWND, cell: &RefCell<State>, id: u64) -> LRESULT {
    let context = cell.try_borrow().ok().and_then(|state| {
        let folder = state.app.folders.iter().find(|folder| folder.id == id)?;
        Some((state.workspace.clone()?, state.group_id, folder.hidden))
    });
    let Some((port, parent, hidden)) = context else {
        return 0;
    };
    let parents = port.folder_parents(id);
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return 0;
    }
    unsafe {
        for (key, title) in [
            (1, "打开文件夹"),
            (2, "新建子文件夹…"),
            (3, "重命名…"),
            (4, "解散虚拟文件夹…"),
            (5, "移出为独立盒子"),
            (6, "前移"),
            (7, "后移"),
        ] {
            AppendMenuW(menu, MF_STRING, key, wide(title).as_ptr());
        }
        AppendMenuW(
            menu,
            MF_STRING,
            8,
            wide(if hidden {
                "恢复显示"
            } else {
                "隐藏文件夹"
            })
            .as_ptr(),
        );
        let moves = CreatePopupMenu();
        if !moves.is_null() {
            for (index, (_, name)) in parents.iter().enumerate() {
                AppendMenuW(moves, MF_STRING, 100 + index, wide(name).as_ptr());
            }
            AppendMenuW(
                menu,
                MF_POPUP,
                moves as usize,
                wide("移入 · 不移动文件").as_ptr(),
            );
        }
        let mut point = zeroed();
        GetCursorPos(&mut point);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            window,
            null(),
        );
        DestroyMenu(menu);
        let action = match choice {
            1 => Some(workspace::Action::OpenFolder(id)),
            2 => Some(workspace::Action::NewFolder(id)),
            3 => Some(workspace::Action::Rename(id)),
            4 => Some(workspace::Action::Remove(id)),
            5 => Some(workspace::Action::ReparentFolder(id, None, None)),
            8 => Some(workspace::Action::SetFoldersHidden(
                parent,
                vec![id],
                !hidden,
            )),
            6 | 7 => {
                port.folder_step(id, choice == 7);
                None
            }
            key if key >= 100 => parents
                .get(key as usize - 100)
                .map(|(parent, _)| workspace::Action::ReparentFolder(id, Some(*parent), None)),
            _ => None,
        };
        if let Some(action) = action {
            port.send(action);
        }
    }
    0
}
