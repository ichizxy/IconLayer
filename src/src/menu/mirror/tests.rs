use super::*;
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HBITMAP};

fn leaf(id: usize) -> Row {
    Row {
        label: "复制(&C)".into(),
        accelerator: "Ctrl+C",
        enabled: true,
        command: Some(id),
        ..Default::default()
    }
}

fn branch(key: usize) -> Row {
    Row {
        label: "动态".into(),
        enabled: true,
        lazy: Some(key),
        ..Default::default()
    }
}

fn read(menu: HMENU, pos: u32) -> AppResult<(String, MENUITEMINFOW)> {
    let mut label = [0u16; 128];
    let mut item = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_STRING | MIIM_ID | MIIM_FTYPE | MIIM_STATE | MIIM_SUBMENU | MIIM_BITMAP,
        cch: label.len() as _,
        dwTypeData: PWSTR(label.as_mut_ptr()),
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, pos, true, &mut item) }.map_err(error)?;
    item.dwTypeData = PWSTR::null();
    Ok((String::from_utf16_lossy(&label[..item.cch as usize]), item))
}

#[test]
fn native_tree_borrows_bitmaps_and_maps_only_enabled_leaves() -> AppResult<()> {
    crate::check::menus::private(|| {
        let bitmap = unsafe { CreateBitmap(16, 16, 1, 32, None) };
        assert!(!bitmap.is_invalid());
        let folder = Row {
            label: "A && B".into(),
            folder: true,
            enabled: true,
            children: vec![
                Row {
                    bitmap,
                    checked: true,
                    ..leaf(0)
                },
                Row::default(),
                Row {
                    enabled: false,
                    bitmap: HBMMENU_CALLBACK,
                    ..leaf(12)
                },
                Row {
                    command: Some(99),
                    ..branch(22)
                },
            ],
            ..Default::default()
        };
        let mut tree = Tree::default();
        let popup = tree.build(
            &[
                folder,
                Row {
                    label: "命令(&M)\tF6".into(),
                    ..leaf(usize::MAX)
                },
            ],
            true,
        )?;
        let (name, item) = read(popup.0, 0)?;
        assert_eq!(name, "A && B");
        let child = item.hSubMenu;
        let (name, item) = read(child, 0)?;
        assert_eq!(name, "复制(&C)\tCtrl+C");
        assert_eq!(item.hbmpItem, bitmap);
        assert!(item.fState.contains(MFS_CHECKED));
        assert_eq!(tree.selected(item.wID)?, Some(0));
        assert!(read(child, 1)?.1.fType.contains(MFT_SEPARATOR));
        for pos in [2, 3] {
            let (_, item) = read(child, pos)?;
            assert!(item.fState.contains(MFS_GRAYED));
            assert_eq!(item.hbmpItem, HBITMAP::default());
            assert_eq!(item.wID, 0);
        }
        let (name, item) = read(popup.0, 1)?;
        assert_eq!(name, "命令(&M)\tF6");
        assert_eq!(tree.selected(item.wID)?, Some(usize::MAX));
        assert!(tree.pending.is_empty());
        assert_eq!(tree.selected(0)?, None);
        assert!(tree.selected(3).is_err());
        drop(popup);
        assert!(!unsafe { IsMenu(child) }.as_bool());
        assert!(unsafe { DeleteObject(bitmap.into()) }.as_bool());
        Ok(())
    })
}

#[test]
fn only_opened_branch_loads_once_even_if_provider_pumps_messages() -> AppResult<()> {
    crate::check::menus::private(|| {
        let owner = HWND::default();
        let mut tree = Tree::default();
        let root = tree.build(&[leaf(30), branch(17), branch(18)], true)?;
        let first = read(root.0, 1)?.1.hSubMenu;
        let other = read(root.0, 2)?.1.hSubMenu;
        let calls = RefCell::new(Vec::new());
        let load = |key| {
            calls.borrow_mut().push(key);
            init(owner, other);
            Ok(match key {
                17 => vec![branch(42)],
                42 => vec![leaf(83)],
                _ => return Err("不应加载其他分支".into()),
            })
        };
        let session = Session {
            owner,
            tree: RefCell::new(tree),
            load: &load,
        };
        let choice = session.track(|| {
            init(owner, root.0);
            init(HWND(std::ptr::dangling_mut()), first);
            assert!(calls.borrow().is_empty());
            assert!(session.track(|| 1).is_err());
            init(owner, first);
            init(owner, first);
            assert_eq!(*calls.borrow(), [17]);
            let nested = unsafe { GetSubMenu(first, 0) };
            init(owner, nested);
            init(owner, nested);
            read(nested, 0).unwrap().1.wID
        })?;
        init(owner, other);
        assert_eq!(*calls.borrow(), [17, 42]);
        assert_eq!(choice, Some(83));
        Ok(())
    })
}

#[test]
fn loader_error_overrides_selection_and_rejects_late_callbacks() -> AppResult<()> {
    crate::check::menus::private(|| {
        let owner = HWND::default();
        let mut tree = Tree::default();
        let root = tree.build(&[branch(2), branch(3), leaf(42)], true)?;
        let first = unsafe { GetSubMenu(root.0, 0) };
        let other = unsafe { GetSubMenu(root.0, 1) };
        let session = Session {
            owner,
            tree: RefCell::new(tree),
            load: &|key| Err(format!("失败：{key}")),
        };
        let result = session.track(|| {
            init(owner, first);
            init(owner, other);
            1
        });
        assert_eq!(result, Err("失败：2".into()));
        assert!(ACTIVE.get().is_null());
        assert!(show(owner, POINT::default(), &[], session.load).is_err());
        Ok(())
    })
}
