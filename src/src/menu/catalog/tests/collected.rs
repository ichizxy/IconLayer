//! Real popup navigation, but an inert provider and no dispatched commands.
use super::*;
use crate::settings::{MenuEntry, MenuOrigin, Preferences};
use std::path::Path;

fn learn(
    req: &Request<'_>,
    shell: &Native,
    menu: HMENU,
) -> AppResult<(Preferences, MenuEntry, String)> {
    let scope = visibility::scope(req.items);
    let path = visibility::Path::root(req.items);
    let top = visibility::identify(scope, &path, &entries(shell)?);
    let archive = top[1].as_ref().unwrap();
    let roots = top
        .iter()
        .flatten()
        .filter(|e| e.persistent())
        .map(|e| e.key.clone())
        .collect::<Vec<_>>();
    let mut path = path.child(archive);
    let mid = unsafe { GetSubMenu(shell.popup.0, 1) };
    if mid != menu {
        let rows = level(mid, &shell.context, shell.count)?;
        let nested = visibility::identify(scope, &path, &rows);
        path = path.child(nested[0].as_ref().unwrap());
    }
    let children = level(menu, &shell.context, shell.count)?;
    let ids = visibility::identify(scope, &path, &children);
    let leaf = ids[0].clone().unwrap();
    assert!(matches!(&leaf.origin, MenuOrigin::Leaf(parents) if parents == &path.keys));
    assert_eq!(ids[1].as_ref().unwrap().origin, MenuOrigin::Fixed);
    let mut prefs = Preferences {
        menu_organization: true,
        ..Default::default()
    };
    let dest = prefs.create_folder(scope, &roots, None, "常用")?;
    let search = &top[3].as_ref().unwrap().key;
    prefs.move_node(scope, &roots, search, Some(&dest), None)?;
    prefs.move_child(&leaf, Some(&dest), Some(search))?;
    Ok((prefs, leaf, dest))
}

fn sample() -> AppResult<(Native, Rc<Counts>, HMENU)> {
    let (mut shell, counts) = menu()?;
    shell.count = 15;
    branch_verb(shell.popup.0, 1, 13)?;
    let archive = unsafe { GetSubMenu(shell.popup.0, 1) };
    Ok((shell, counts, archive))
}

#[test]
fn private_collected_three_styles() -> AppResult<()> {
    // A native popup hook can outlive a previous fixture's STA and unload
    // while this popup is tracking. Keep all three styles on one fresh STA
    // without inheriting other tests' process-wide menu state.
    crate::check::menus::process::private_test(|| {
        shellcheck::with_owner("Collected", |owner| {
            let target = crate::fixture::project_target()?;
            let out = if let Some(path) = std::env::var_os("ICON_LAYER_SETTINGS_CAPTURE")
                && Path::new(&path).starts_with(target)
            {
                let out = Path::new(&path).join("menu-collected");
                std::fs::create_dir(&out).map_err(|e| e.to_string())?;
                out
            } else {
                crate::fixture::fresh_dir("menu-collected")?
            };
            let item = Bound::item("mock".into(), None);
            let mut req = Request {
                owner,
                at: POINT { x: 64, y: 60 },
                ..request(&item)
            };
            let policy = policy(&req)?;
            let (shell, counts, child) = sample()?;
            let mut list = Catalog::new(&req, &shell, &policy)?;
            assert_eq!(counts.branch.get(), 0);
            list.load(list.rows[0].lazy.unwrap(), &req, &shell, &policy)?;
            let (mut prefs, leaf, _) = learn(&req, &shell, child)?;
            let MenuOrigin::Leaf(parents) = leaf.origin else {
                unreachable!()
            };
            prefs.hidden.insert((leaf.scope, parents[0].clone()));
            Session::fixture(out.clone()).commit(prefs.clone())?;
            let session = Session::fixture(out.clone());
            assert_eq!(session.current().hidden, prefs.hidden);
            assert_eq!(session.current().organization, prefs.organization);
            for mode in Mode::ALL {
                req.mode = mode;
                session.in_menu(|| choose(&req, &policy, &out))?;
            }
            Ok(())
        })
    })
}

fn choose(req: &Request<'_>, policy: &files::Policy, out: &Path) -> AppResult<()> {
    let (shell, counts, menu) = sample()?;
    // New context, same canonical child at a different offset.
    unsafe {
        AppendMenuW(menu, MF_CHECKED, 6, w!("解压到此处")).map_err(error)?;
        AppendMenuW(menu, MF_SEPARATOR, 0, None).map_err(error)?;
        AppendMenuW(menu, MF_STRING, 5, w!("其他格式")).map_err(error)?;
    }
    let mut list = Catalog::new(req, &shell, policy)?;
    let rows = std::mem::take(&mut list.rows);
    assert!(!rows.iter().any(|r| r.label == "7-Zip"));
    let dest = rows.iter().position(|r| r.folder).unwrap();
    assert_eq!(rows.last().unwrap().label, "桌面管理(&M)");
    assert_eq!(rows.iter().filter(|r| r.forward_accelerators).count(), 1);
    let path = [dest, 0];
    let source = RefCell::new(&mut list);
    let load = |id| {
        let rows = source.borrow_mut().load(id, req, &shell, policy)?;
        assert_eq!(rows.len(), 2);
        assert!(rows[0].checked && rows[1].label.contains("Everything"));
        Ok(rows)
    };
    assert_eq!(counts.branch.get(), 0);
    let png = out.join(format!("collected-{}", req.mode.name()));
    let selected = if crate::menu::presenter::Style::for_mode(req.mode).is_none() {
        probe::grouped::drive(req.owner, &path, &png, || {
            mirror::show(req.owner, req.at, &rows, &load)
        })?
    } else {
        presenter::management::grouped(req, &rows, &path, &png, &load)?
    }
    .ok_or("未选择收纳命令")?;
    let choice = list.resolve(&shell, selected)?;
    assert_eq!(
        choice,
        Choice::Native {
            offset: 5,
            verb: "extension"
        }
    );
    files::guard(&shell, 5, policy)?;
    assert_eq!(counts.branch.get(), 1);
    assert_eq!(unsafe { GetMenuItemCount(Some(menu)) }, 3);
    drop(list);
    assert_eq!((counts.closed.get(), counts.calls.get()), (2, 0));
    println!(
        "{:?}: hidden source, selected={choice:?}, provider intact, one lazy init, calls=0",
        req.mode
    );
    Ok(())
}

#[test]
fn hidden_ancestors_do_not_own_a_moved_leaf() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("mock".into(), None);
        let mut req = request(&item);
        let policy = policy(&req)?;
        let root = crate::fixture::fresh_dir("nested-visibility")?;
        for mode in Mode::ALL {
            req.mode = mode;
            for case in [
                "root", "middle", "both", "folder", "leaf", "disabled", "restored",
            ] {
                let (shell, count, archive) = sample()?;
                let child = unsafe { CreatePopupMenu() }.map_err(error)?;
                unsafe {
                    AppendMenuW(archive, MF_POPUP, child.0 as _, w!("更多")).map_err(error)?;
                    branch_verb(archive, 0, 14)?;
                    AppendMenuW(child, MF_STRING, 3, w!("解压")).map_err(error)?;
                    AppendMenuW(child, MF_STRING, 5, w!("其他格式")).map_err(error)?;
                }
                let (mut prefs, leaf, folder) = learn(&req, &shell, child)?;
                let MenuOrigin::Leaf(path) = &leaf.origin else {
                    unreachable!()
                };
                let hidden_root = !matches!(case, "middle" | "restored");
                if hidden_root {
                    prefs.hidden.insert((leaf.scope, path[0].clone()));
                }
                if matches!(case, "middle" | "both") {
                    prefs.hidden.insert((leaf.scope, path[1].clone()));
                }
                if case == "leaf" {
                    prefs.hidden.insert((leaf.scope, leaf.key.clone()));
                }
                if case == "folder" {
                    prefs.hidden.insert((leaf.scope, folder));
                }
                if case == "disabled" {
                    unsafe {
                        let _ = EnableMenuItem(archive, 0, MF_BYPOSITION | MF_DISABLED);
                    }
                }
                Session::fixture(root.clone()).commit(prefs.clone())?;
                let session = Session::fixture(root.clone());
                assert_eq!(session.current().hidden, prefs.hidden);
                session.in_menu(|| -> AppResult<()> {
                    let mut list = Catalog::new(&req, &shell, &policy)?;
                    let folder = list.rows.iter().find(|r| r.folder).cloned();
                    let provider = list
                        .rows
                        .iter()
                        .find(|r| r.label == "7-Zip")
                        .and_then(|r| r.lazy);
                    assert_eq!(provider.is_none(), hidden_root);
                    assert_eq!(count.branch.get(), 0);
                    if case == "folder" {
                        assert!(folder.is_none());
                        return Ok(());
                    }
                    let folder = folder.unwrap();
                    let moved = if let Some(page) = folder.lazy {
                        list.load(page, &req, &shell, &policy)?
                    } else {
                        folder.children
                    };
                    if matches!(case, "disabled" | "leaf") {
                        assert_eq!(moved.len(), 1);
                        assert_eq!(count.root.get(), 1);
                    } else {
                        let choice = list.resolve(&shell, moved[0].command.unwrap())?;
                        assert_eq!(
                            choice,
                            Choice::Native {
                                offset: 2,
                                verb: "extension"
                            }
                        );
                    }
                    if let Some(page) = provider {
                        let source = list.load(page, &req, &shell, &policy)?;
                        if case == "middle" {
                            assert!(source.is_empty());
                        } else {
                            let others =
                                list.load(source[0].lazy.unwrap(), &req, &shell, &policy)?;
                            assert_eq!(others.len(), 1);
                            assert_eq!(others[0].label, "其他格式");
                        }
                    }
                    assert_eq!(count.branch.get(), u32::from(case != "leaf"));
                    Ok(())
                })?;
                assert_eq!(count.calls.get(), 0);
            }
            println!(
                "{mode:?} hidden root / middle / both, masked destination, disabled, reopened=pass"
            );
        }
        Ok(())
    })
}

#[test]
fn nested_leaf_refuses_missing_ambiguous_disabled_or_changed_routes() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("mock".into(), None);
        let req = request(&item);
        let policy = policy(&req)?;
        for case in [
            "missing",
            "provider",
            "ambiguous",
            "disabled",
            "late_duplicate",
            "changed_parent",
            "renamed",
            "hidden",
            "hidden_folder",
            "restored",
        ] {
            let (shell, counts, archive) = sample()?;
            let child = unsafe { CreatePopupMenu() }.map_err(error)?;
            unsafe {
                AppendMenuW(archive, MF_POPUP, child.0 as _, w!("更多")).map_err(error)?;
                branch_verb(archive, 0, 14)?;
                AppendMenuW(child, MF_STRING, 3, w!("解压")).map_err(error)?;
                AppendMenuW(child, MF_STRING, 5, w!("解压")).map_err(error)?;
            }
            let (mut prefs, leaf, dest) = learn(&req, &shell, child)?;
            unsafe {
                match case {
                    "missing" => RemoveMenu(child, 0, MF_BYPOSITION).map_err(error)?,
                    "provider" => {
                        let second = CreatePopupMenu().map_err(error)?;
                        AppendMenuW(archive, MF_POPUP, second.0 as _, w!("更多")).map_err(error)?;
                        branch_verb(archive, 1, 15)?;
                    }
                    "ambiguous" => AppendMenuW(child, MF_DISABLED, 6, w!("别名")).map_err(error)?,
                    "disabled" => {
                        let _ = EnableMenuItem(child, 0, MF_BYPOSITION | MF_DISABLED);
                    }
                    "hidden" => {
                        prefs.hidden.insert((leaf.scope, leaf.key.clone()));
                    }
                    "hidden_folder" => {
                        prefs.hidden.insert((leaf.scope, dest));
                    }
                    "restored" => prefs.move_child(&leaf, None, None)?,
                    _ => {}
                }
            }
            let session = Session::new(false, false);
            session.commit(prefs)?;
            session.in_menu(|| -> AppResult<()> {
                let mut list = Catalog::new(&req, &shell, &policy)?;
                let folder = list.rows.iter().find(|r| r.folder).cloned();
                let archive_rows = list.load(list.rows[0].lazy.unwrap(), &req, &shell, &policy)?;
                let original = list.load(archive_rows[0].lazy.unwrap(), &req, &shell, &policy)?;
                if case == "hidden_folder" {
                    assert!(folder.is_none() && original.len() == 1);
                    return Ok(());
                }
                let folder = folder.unwrap();
                let imported = match folder.lazy {
                    Some(id) => list.load(id, &req, &shell, &policy)?,
                    None => folder.children,
                };
                if matches!(
                    case,
                    "missing" | "provider" | "ambiguous" | "hidden" | "restored"
                ) {
                    assert_eq!(imported.len(), 1, "{case}");
                    assert_eq!(
                        original.len(),
                        match case {
                            "provider" | "restored" => 2,
                            "ambiguous" => 3,
                            _ => 1,
                        }
                    );
                    return Ok(());
                }
                assert_eq!((imported.len(), original.len()), (2, 1));
                let id = imported[0].command.unwrap();
                if case != "disabled" {
                    assert!(list.resolve(&shell, id).is_ok());
                }
                unsafe {
                    match case {
                        "late_duplicate" => {
                            AppendMenuW(child, MF_STRING, 6, w!("别名")).map_err(error)?
                        }
                        "changed_parent" => {
                            let _ = EnableMenuItem(archive, 0, MF_BYPOSITION | MF_DISABLED);
                        }
                        "renamed" => ModifyMenuW(child, 0, MF_BYPOSITION, 3, w!("另一命令"))
                            .map_err(error)?,
                        _ => assert!(!imported[0].enabled()),
                    }
                }
                assert!(list.resolve(&shell, id).is_err(), "{case}");
                Ok(())
            })?;
            assert_eq!((counts.branch.get(), counts.calls.get()), (1, 0));
            println!("nested: {case} ok");
        }
        Ok(())
    })
}

#[test]
fn live_collected_command_follows_unique_provider_not_old_positions() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("mock".into(), None);
        let req = request(&item);
        let policy = files::Policy::shell(Arrangement::default());
        let (shell, counts, child) = sample()?;
        unsafe {
            AppendMenuW(child, MF_STRING, 3, w!("解压")).map_err(error)?;
            AppendMenuW(child, MF_STRING, 5, w!("其他")).map_err(error)?;
        }
        let (prefs, _, _) = learn(&req, &shell, child)?;
        let session = Session::new(false, false);
        session.commit(prefs)?;
        session.in_menu(|| -> AppResult<()> {
            let mut list = Catalog::session(&req, &shell, &policy)?;
            let index = list.rows.iter().find(|r| r.folder).unwrap().lazy.unwrap();
            let rows = list.load(index, &req, &shell, &policy)?;
            let id = rows[0].command.unwrap();
            unsafe {
                InsertMenuW(shell.popup.0, 0, MF_BYPOSITION, 7, w!("新增")).map_err(error)?;
                RemoveMenu(child, 3, MF_BYCOMMAND).map_err(error)?;
                assert!(list.resolve(&shell, id).is_err());
                AppendMenuW(child, MF_STRING, 3, w!("更名")).map_err(error)?;
                assert!(list.resolve(&shell, id).is_ok());
                AppendMenuW(child, MF_DISABLED, 6, w!("同动词")).map_err(error)?;
                assert!(list.resolve(&shell, id).is_err());
                RemoveMenu(child, 6, MF_BYCOMMAND).map_err(error)?;
            }
            let original::Pick::Shell(selected) = list.finish(&shell, id)? else {
                panic!()
            };
            assert_eq!(selected.offset, 2);
            assert_eq!(counts.calls.get(), 0);
            Ok(())
        })
    })
}

#[test]
fn lazy_radio_state_and_callback_bitmap_rechecked_on_reopen() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("mock".into(), None);
        let req = request(&item);
        let policy = files::Policy::shell(Arrangement::default());
        let (shell, counts, child) = sample()?;
        let mut list = Catalog::session(&req, &shell, &policy)?;
        let index = list.rows.iter().find_map(|r| r.lazy).unwrap();
        assert_eq!(counts.branch.get(), 0);
        let first = list.load(index, &req, &shell, &policy)?;
        assert!(first[0].checked && !first[0].radio);
        let stale = first[0].command.unwrap();
        list.close(index)?;
        let radio = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as _,
            fMask: MIIM_FTYPE | MIIM_STATE,
            fType: MFT_RADIOCHECK,
            fState: MFS_CHECKED | MFS_DEFAULT,
            ..Default::default()
        };
        let callback = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as _,
            fMask: MIIM_BITMAP,
            hbmpItem: HBMMENU_CALLBACK,
            ..Default::default()
        };
        unsafe {
            SetMenuItemInfoW(child, 0, true, &radio).map_err(error)?;
            SetMenuItemInfoW(child, 1, true, &callback).map_err(error)?;
        }
        let second = list.load(index, &req, &shell, &policy)?;
        assert_eq!(second.len(), 1);
        assert!(second[0].radio && second[0].checked && second[0].default_item);
        assert!(list.resolve(&shell, stale).is_err());
        let id = second[0].command.unwrap();
        assert!(matches!(list.finish(&shell, id)?, original::Pick::Shell(_)));
        assert_eq!(
            (counts.root.get(), counts.branch.get(), counts.closed.get()),
            (1, 2, 3)
        );
        assert_eq!(counts.calls.get(), 0);
        Ok(())
    })
}

#[test]
fn live_special_and_duplicate_slots_never_navigate_implicitly() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("mock".into(), None);
        let req = request(&item);
        let policy = files::Policy::shell(Arrangement::default());
        let (shell, counts, child) = sample()?;
        unsafe {
            AppendMenuW(shell.popup.0, MF_STRING, 1, w!("重复")).map_err(error)?;
            AppendMenuW(shell.popup.0, MF_STRING, 80, w!("越界")).map_err(error)?;
            AppendMenuW(child, MF_OWNERDRAW, 5, None).map_err(error)?;
        }
        let mut list = Catalog::session(&req, &shell, &policy)?;
        let index = list.rows.iter().find_map(|r| r.lazy).unwrap();
        let rows = list.load(index, &req, &shell, &policy)?;
        assert!(rows.is_empty());
        assert!(
            !list
                .rows
                .iter()
                .any(|row| matches!(row.label.as_str(), "重复" | "越界"))
        );
        assert_eq!(
            list.choices
                .iter()
                .filter(|&&c| c == Choice::System)
                .count(),
            1
        );
        assert!(
            list.choices
                .iter()
                .any(|c| matches!(c, Choice::Native { offset: 1, .. }))
        );
        let id = list
            .rows
            .iter()
            .find(|r| r.label.starts_with("完整原生菜单"))
            .unwrap()
            .command
            .unwrap();
        assert!(matches!(
            list.finish(&shell, id)?,
            original::Pick::Host(Choice::System)
        ));
        assert_eq!(counts.calls.get(), 0);
        Ok(())
    })
}
