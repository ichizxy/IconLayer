use super::*;
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HBITMAP};

pub(super) fn leaf(id: usize) -> Row {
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
fn lazy_mirror_preserves_stale_item_after_open() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = crate::fixture::fresh_dir("sync")?;
        let path = root.join("item.txt");
        std::fs::write(&path, b"original").unwrap();
        let bound = crate::snapshot::Bound::capture(&path)?;
        let owner = HWND::default();
        let mut tree = Tree::default();
        let popup = tree.build(&[branch(7)], true)?;
        let child = read(popup.0, 0)?.1.hSubMenu;
        let session = Session {
            owner,
            tree: RefCell::new(tree),
            busy: Cell::default(),
            close: &|_| Ok(()),
            load: &|key| {
                assert_eq!(key, 7);
                bound.validate()?;
                Ok(vec![leaf(1)])
            },
        };
        let result = session.track_on(PopupHost::surface(owner), |_| {
            assert!(bound.valid());
            std::fs::rename(&path, root.join("original.txt")).unwrap();
            std::fs::write(&path, b"replacement").unwrap();
            init(owner, child);
            0
        });
        let failure = result.unwrap_err();
        assert_eq!(failure, bound.validate().unwrap_err());
        assert!(session.tree.borrow().commands.is_empty());
        assert_eq!(failure.diagnostic_code(), "stale_item");
        Ok(())
    })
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
        tree.pages.active.extend([popup.0, child]);
        tree.receipt = Some(tree.witness(child, item.wID)?);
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
        tree.receipt = Some(tree.witness(popup.0, item.wID)?);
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
            busy: Cell::default(),
            close: &|_| Ok(()),
            load: &load,
        };
        let key = std::ptr::from_ref(&session) as usize;
        assert!(!active(key));
        let choice = session.track(|| {
            assert!(active(key));
            assert!(!active(key.wrapping_add(1)));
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
            let id = read(nested, 0).unwrap().1.wID;
            selected(owner, WPARAM(id as _), LPARAM(nested.0 as _));
            id
        })?;
        assert!(!active(key));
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
            busy: Cell::default(),
            close: &|_| Ok(()),
            load: &|key| Err(format!("失败：{key}").into()),
        };
        let result = session.track(|| {
            init(owner, first);
            init(owner, other);
            1
        });
        assert_eq!(result, Err("失败：2".into()));
        assert!(ACTIVE.get().is_null());
        assert!(
            show(owner, POINT::default(), &[], &|key| (session.load)(key)
                .map_err(Into::into))
            .is_err()
        );
        Ok(())
    })
}

#[test]
fn reopen_revokes_old_ids_and_keeps_selected_path() -> AppResult<()> {
    crate::check::menus::private(|| {
        let owner = HWND::default();
        let mut tree = Tree::default();
        let root = tree.build(&[branch(2)], true)?;
        let first = read(root.0, 0)?.1.hSubMenu;
        let closed = RefCell::new(Vec::new());
        let session = Session {
            owner,
            tree: RefCell::new(tree),
            busy: Cell::default(),
            close: &|key| {
                closed.borrow_mut().push(key);
                init(owner, first);
                Ok(())
            },
            load: &|key| {
                Ok(match key {
                    2 => vec![branch(3)],
                    3 => vec![leaf(20 + closed.borrow().len())],
                    _ => unreachable!(),
                })
            },
        };
        let choose = || {
            init(owner, first);
            let child = read(first, 0).unwrap().1.hSubMenu;
            init(owner, child);
            let id = read(child, 0).unwrap().1.wID;
            selected(owner, WPARAM(id as _), LPARAM(child.0 as _));
            uninit(owner, child);
            uninit(owner, first);
            id
        };
        let result = session.track(|| {
            let stale = choose();
            let fresh = choose();
            assert!(session.tree.borrow_mut().selected(stale).is_err());
            fresh
        })?;
        assert_eq!(result, Some(22));
        assert_eq!(*closed.borrow(), [3, 2]);
        Ok(())
    })
}

#[test]
fn identical_id_from_another_popup_is_not_a_receipt() -> AppResult<()> {
    crate::check::menus::private(|| {
        let owner = HWND::default();
        let mut tree = Tree::default();
        let root = tree.build(&[leaf(9)], true)?;
        let copy = Tree::default().build(&[leaf(9)], true)?;
        let session = Session {
            owner,
            tree: RefCell::new(tree),
            busy: Cell::default(),
            load: &|_| unreachable!(),
            close: &|_| unreachable!(),
        };
        assert!(
            session
                .track(|| {
                    init(owner, root.0);
                    init(owner, copy.0);
                    selected(owner, WPARAM(1), LPARAM(root.0.0 as _));
                    assert!(session.tree.borrow().receipt.is_some());
                    selected(owner, WPARAM(1), LPARAM(copy.0.0 as _));
                    1
                })
                .is_err()
        );
        Ok(())
    })
}

#[test]
fn detached_display_requires_live_witness_and_unchanged_source() -> AppResult<()> {
    crate::check::menus::private(|| {
        for case in [
            "closed",
            "lost",
            "withdrawn",
            "duplicate",
            "disabled",
            "reopened",
            "conflict",
        ] {
            let owner = HWND::default();
            let mut tree = Tree::default();
            let root = tree.build(&[leaf(90), leaf(91)], true)?;
            let copy = Tree::default().build(&[leaf(9)], true)?;
            let data = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as _,
                fMask: MIIM_DATA,
                dwItemData: tree.binding(1)?.stamp,
                ..Default::default()
            };
            unsafe { SetMenuItemInfoW(copy.0, 0, true, &data) }.map_err(error)?;
            let session = Session {
                owner,
                tree: RefCell::new(tree),
                busy: Cell::default(),
                load: &|_| unreachable!(),
                close: &|_| unreachable!(),
            };
            let result = session.track(|| {
                init(owner, copy.0);
                selected(owner, WPARAM(1), LPARAM(copy.0.0 as _));
                assert!(session.tree.borrow().receipt.is_some());
                if case == "disabled" {
                    unsafe {
                        let _ = EnableMenuItem(copy.0, 1, MF_GRAYED);
                    }
                }
                if case != "lost" {
                    uninit(owner, copy.0);
                }
                if case == "reopened" {
                    init(owner, copy.0);
                }
                drop(copy);
                match case {
                    "withdrawn" => unsafe { DeleteMenu(root.0, 1, MF_BYCOMMAND).unwrap() },
                    "duplicate" => unsafe {
                        AppendMenuW(root.0, MF_STRING, 1, windows::core::w!("重复")).unwrap()
                    },
                    "conflict" => return 2,
                    _ => {}
                }
                1
            });
            if case == "closed" {
                assert_eq!(result?, Some(90));
            } else {
                assert!(result.is_err(), "{case}");
            }
        }
        Ok(())
    })
}

#[test]
fn stamped_skin_survives_dead_sibling_but_not_a_live_conflict() -> AppResult<()> {
    crate::check::menus::private(|| {
        let mut tree = Tree::default();
        let _root = tree.build(&[leaf(90)], true)?;
        let copy = Tree::default().build(&[leaf(9), branch(7), branch(8)], true)?;
        let dead = read(copy.0, 1)?.1.hSubMenu;
        let live = read(copy.0, 2)?.1.hSubMenu;
        let item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as _,
            fMask: MIIM_DATA | MIIM_FTYPE,
            fType: MFT_OWNERDRAW,
            dwItemData: tree.binding(1)?.stamp,
            ..Default::default()
        };
        unsafe {
            SetMenuItemInfoW(copy.0, 0, true, &item).map_err(error)?;
            DestroyMenu(dead).map_err(error)?;
        }
        tree.pages.active.push(copy.0);
        tree.receipt = Some(tree.witness(copy.0, 1)?);
        assert_eq!(tree.selected(1)?, Some(90));
        unsafe { AppendMenuW(live, MF_OWNERDRAW, 1, None) }.map_err(error)?;
        assert!(tree.selected(1).is_err());
        assert!(tree.witness(copy.0, 1).is_err());
        tree.pages.active.push(dead);
        assert!(tree.witness(dead, 1).is_err());
        Ok(())
    })
}

#[test]
fn owner_draw_replacement_cannot_substitute_a_pair_of_matching_ids() -> AppResult<()> {
    crate::check::menus::private(|| {
        let mut tree = Tree::default();
        let _root = tree.build(&[leaf(90), leaf(91)], true)?;
        let copy = Tree::default().build(&[leaf(9), leaf(10)], true)?;
        let item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as _,
            fMask: MIIM_DATA | MIIM_FTYPE | MIIM_STATE,
            fType: MFT_OWNERDRAW,
            fState: MFS_HILITE,
            dwItemData: 42,
            ..Default::default()
        };
        unsafe { SetMenuItemInfoW(copy.0, 0, true, &item) }.map_err(error)?;
        assert!(tree.witness(copy.0, 1).is_err());
        tree.pages.active.push(copy.0);
        assert!(tree.witness(copy.0, 1).is_err());
        Ok(())
    })
}

#[test]
fn static_group_keeps_original_slots_after_visiting_dynamic_branch() -> AppResult<()> {
    crate::check::menus::private(|| {
        let owner = HWND::default();
        let mut tree = Tree::default();
        let group = Row {
            label: "常用工具".into(),
            folder: true,
            enabled: true,
            children: vec![leaf(90), Row::default(), leaf(91)],
            ..Default::default()
        };
        let root = tree.build(&[group, branch(3)], true)?;
        let original = read(root.0, 0)?.1.hSubMenu;
        let other = read(root.0, 1)?.1.hSubMenu;
        let copy = Tree::default().build(&[leaf(9)], true)?;
        let data = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as _,
            fMask: MIIM_DATA,
            dwItemData: tree.binding(1)?.stamp,
            ..Default::default()
        };
        unsafe { SetMenuItemInfoW(copy.0, 0, true, &data) }.map_err(error)?;
        let session = Session {
            owner,
            tree: RefCell::new(tree),
            busy: Cell::default(),
            load: &|_| Ok(vec![leaf(40)]),
            close: &|_| Ok(()),
        };
        let result = session.track(|| {
            init(owner, original);
            init(owner, copy.0);
            uninit(owner, copy.0);
            init(owner, other);
            let stale = read(other, 0).unwrap().1.wID;
            uninit(owner, other);
            init(owner, copy.0);
            assert!(session.tree.borrow().binding(stale).is_err());
            selected(owner, WPARAM((0x8180 << 16) | 1), LPARAM(copy.0.0 as _));
            uninit(owner, copy.0);
            1
        })?;
        assert_eq!(result, Some(90));
        Ok(())
    })
}

#[test]
fn closed_static_group_cannot_witness_a_late_selection_until_reopened() -> AppResult<()> {
    crate::check::menus::private(|| {
        let owner = HWND::default();
        for reopen in [false, true] {
            let mut tree = Tree::default();
            let group = Row {
                label: "常用工具".into(),
                folder: true,
                enabled: true,
                children: vec![leaf(90)],
                ..Default::default()
            };
            let root = tree.build(&[group, branch(3)], true)?;
            let original = read(root.0, 0)?.1.hSubMenu;
            let other = read(root.0, 1)?.1.hSubMenu;
            let session = Session {
                owner,
                tree: RefCell::new(tree),
                busy: Cell::default(),
                load: &|_| Ok(vec![leaf(40)]),
                close: &|_| Ok(()),
            };
            let result = session.track(|| {
                init(owner, original);
                uninit(owner, original);
                init(owner, other);
                if reopen {
                    uninit(owner, other);
                    init(owner, original);
                }
                selected(owner, WPARAM(1), LPARAM(original.0 as _));
                if reopen {
                    uninit(owner, original);
                }
                1
            });
            if reopen {
                assert_eq!(result?, Some(90));
            } else {
                assert!(result.is_err());
            }
        }
        Ok(())
    })
}

#[test]
fn recursive_leaf_requires_current_highlight_identity_and_availability() {
    let leaf = MENUITEMINFOW {
        wID: 3,
        dwItemData: 97,
        fType: MFT_OWNERDRAW,
        fState: MFS_HILITE,
        ..Default::default()
    };
    assert!(Pages::confirm_leaf(leaf, 3, 97, true).is_ok());
    for invalid in [
        MENUITEMINFOW { wID: 4, ..leaf },
        MENUITEMINFOW {
            dwItemData: 98,
            ..leaf
        },
        MENUITEMINFOW {
            fState: MFS_ENABLED,
            ..leaf
        },
        MENUITEMINFOW {
            fState: MFS_DISABLED | MFS_HILITE,
            ..leaf
        },
        MENUITEMINFOW {
            fType: MFT_SEPARATOR | MFT_OWNERDRAW,
            ..leaf
        },
        MENUITEMINFOW {
            hSubMenu: HMENU(std::ptr::dangling_mut()),
            ..leaf
        },
    ] {
        assert!(Pages::confirm_leaf(invalid, 3, 97, true).is_err());
    }
}

#[test]
fn mirror_parent_rejects_live_conflicts_and_disabled_edges() -> AppResult<()> {
    crate::check::menus::private(|| {
        let mut tree = Tree::default();
        let popup = tree.build(&[branch(1), leaf(2)], true)?;
        let child = unsafe { GetSubMenu(popup.0, 0) };
        let parent = |id| crate::menu::layout::mirror_parent(popup.0, child, id);
        assert_eq!(parent(2)?, 0);
        assert!(parent(1).is_err());
        let _ = unsafe { EnableMenuItem(popup.0, 0, MF_BYPOSITION | MF_GRAYED) };
        assert!(parent(2).is_err());
        Ok(())
    })
}
