//! The fixture can project a daily menu, never execute a daily command.
use super::*;
use ShelfAction::*;

fn fixture(req: &Request<'_>, policy: &files::Policy) -> AppResult<(Native, Rc<Counts>)> {
    let (mut shell, counts) = menu()?;
    // No leading separator: the root path stays the same with filtering on or off.
    unsafe { RemoveMenu(shell.popup.0, 0, MF_BYPOSITION) }.map_err(error)?;
    if req.items.is_empty() {
        let layout = layout::Layout::attach(&shell, false, true)?;
        layout.configure(&policy.view)?;
        shell.layout = Some(Rc::new(layout));
    }
    Ok((shell, counts))
}

#[test]
fn desktop_management_is_one_optional_branch_across_renderers() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = Bound::item("mock".into(), None);
        let mut req = Request {
            items: &[],
            ..request(&dir)
        };
        let session = Session::new(false, false);
        let mut policy = policy(&req)?;
        policy.live = true;
        policy.view = Arrangement::read(&crate::model::Desktop::default());
        for organize in [false, true] {
            for show in [true, false] {
                let mut prefs = session.current();
                prefs.menu_organization = organize;
                prefs.desktop_submenu = show;
                session.commit(prefs)?;
                session.in_menu(|| -> AppResult<()> {
                    for mode in Mode::ALL {
                        req.mode = mode;
                        let (shell, counts) = fixture(&req, &policy)?;
                        let list = Catalog::new(&req, &shell, &policy)?;
                        let matching: Vec<_> = list
                            .rows
                            .iter()
                            .filter(|r| r.label == desktop_submenu::TITLE)
                            .collect();
                        assert_eq!(matching.len(), usize::from(show));
                        assert!(!list.rows.iter().any(|r| r.label == "IconLayer"));
                        assert!(list.rows.iter().any(|r| r.label == layout::ARRANGE_TITLE));
                        if show {
                            let actions = matching[0]
                                .children
                                .iter()
                                .filter_map(|r| r.command)
                                .map(|i| list.choices[i])
                                .collect::<Vec<_>>();
                            assert_eq!(
                                actions,
                                desktop_submenu::COMMANDS
                                    .iter()
                                    .map(|c| c.1)
                                    .collect::<Vec<_>>()
                            );
                        }
                        assert_eq!(counts.calls.get(), 0);
                    }
                    req.mode = Mode::Native;
                    let (shell, _) = fixture(&req, &policy)?;
                    let group = manager::Group::attach(&shell, &req, Some(&policy), false)?;
                    let root = shell.popup.0;
                    if desktop_submenu::preference(&req, policy.live) == Some(true) {
                        desktop_submenu::Submenu::attach(root)?;
                    }
                    let rows = entries(&shell)?;
                    assert_eq!(
                        rows.iter()
                            .filter(|r| r.name == desktop_submenu::TITLE)
                            .count(),
                        usize::from(show)
                    );
                    assert!(!rows.iter().any(|r| r.name == "IconLayer"));
                    let refresh = rows
                        .iter()
                        .find(|r| r.name == shortcuts::REFRESH.title)
                        .unwrap();
                    assert_eq!(
                        shell.selected(refresh.id, None, Some(group))?,
                        Some(Choice::Application(Action::Refresh))
                    );
                    let first = unsafe { GetMenuItemID(group.menu, 0) };
                    // An empty desktop cannot sort, but visibility always works.
                    assert!(shell.selected(first, None, Some(group)).is_err());
                    let visible = policy
                        .view
                        .entries
                        .iter()
                        .find(|r| r.action == Action::Layout(crate::model::LayoutAction::Visible))
                        .unwrap();
                    assert_eq!(
                        shell.selected(visible.id, None, Some(group))?,
                        Some(Choice::Application(visible.action))
                    );
                    Ok(())
                })?;
                session.with_management(|| {
                    assert_eq!(desktop_submenu::preference(&req, true), Some(true))
                });
                assert_eq!(session.current().desktop_submenu, show);
            }
        }
        Ok(())
    })
}

#[test]
fn only_live_layer_can_offer_shelf_commands() -> AppResult<()> {
    crate::check::menus::private(|| {
        let items = [
            Bound::item("::one".into(), None),
            Bound::item("::two".into(), None),
        ];
        let mut req = request(&items[0]);
        for count in 0..=2 {
            req.items = &items[..count];
            for (layer, live) in [(true, false), (false, true), (true, true)] {
                req.layer = layer;
                let mut policy = policy(&req)?;
                assert!(!policy.live);
                policy.live = live;
                let expected = if !layer || !live {
                    &[][..]
                } else if count == 0 {
                    &[CreateBox, CreateDock, Manage][..]
                } else {
                    &[Collect, CreateBox, CreateDock][..]
                };
                let (shell, _) = fixture(&req, &policy)?;
                let list = Catalog::new(&req, &shell, &policy)?;
                let visible = list
                    .choices
                    .iter()
                    .filter_map(|choice| match choice {
                        Choice::Application(Action::Shelf(s)) => Some(*s),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(visible, expected);
                if count == 0 {
                    assert!(Row::forwarded(&list.rows, "F5").is_some());
                }
                let (parent, index) = Row::forwarded(&list.rows, "Ctrl+Alt+M").unwrap();
                let settings = &list.rows[parent].children[index];
                assert!(!settings.submenu());
                assert!(list.rows[parent].children.iter().all(|row| !row.submenu()
                    || matches!(
                        row.label.as_str(),
                        manager::SHELF_TITLE | layout::ARRANGE_TITLE | "快速新建(&W)"
                    )));
                assert_eq!(
                    list.choices[settings.command.unwrap()],
                    Choice::Application(Action::Settings)
                );
                for complete in [false, true] {
                    let (shell, counts) = fixture(&req, &policy)?;
                    let group = manager::Group::attach(&shell, &req, Some(&policy), complete)?;
                    let children = level(group.menu, &shell.context, 0)?;
                    let settings = children
                        .iter()
                        .find(|row| row.name == shortcuts::SETTINGS.title)
                        .unwrap();
                    assert_eq!(
                        shell.selected(settings.id, None, Some(group))?,
                        Some(Choice::Application(Action::Settings))
                    );
                    assert_eq!(
                        children.iter().any(|row| row.name == "完整原生菜单(&Y)"),
                        !complete
                    );
                    assert!(children.iter().all(|row| {
                        row.child.is_invalid()
                            || row.name == manager::SHELF_TITLE
                            || shell
                                .layout
                                .as_ref()
                                .is_some_and(|layout| layout.arrange == row.child)
                    }));
                    let shelf = children.iter().find(|row| row.name == manager::SHELF_TITLE);
                    assert_eq!(shelf.is_some(), !expected.is_empty());
                    let Some(shelf) = shelf else {
                        assert!(shell.selected(0x8510, None, Some(group)).is_err());
                        continue;
                    };
                    let commands = level(shelf.child, &shell.context, 0)?;
                    assert_eq!(commands.len(), expected.len());
                    for (row, &action) in commands.iter().zip(expected) {
                        assert_eq!(
                            shell.selected(row.id, None, Some(group))?,
                            Some(Choice::Application(Action::Shelf(action)))
                        );
                    }
                    let id = commands[0].id;
                    let select = || shell.selected(id, None, Some(group));
                    unsafe {
                        let _ = EnableMenuItem(shelf.child, id, MF_BYCOMMAND | MF_GRAYED);
                        assert!(select().is_err());
                        let _ = EnableMenuItem(shelf.child, id, MF_BYCOMMAND | MF_ENABLED);
                        AppendMenuW(shell.popup.0, MF_STRING, id as _, w!("重复"))
                            .map_err(error)?;
                        assert!(select().is_err());
                        RemoveMenu(shelf.child, id, MF_BYCOMMAND).map_err(error)?;
                        assert!(select().is_err());
                    }
                    assert_eq!(counts.calls.get(), 0);
                }
            }
        }
        Ok(())
    })
}

#[test]
fn private_shelf_popup_choices() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        shellcheck::with_owner("ShelfMenu", |owner| {
            let out = crate::fixture::fresh_dir("menu-shelf")?;
            println!("shelf_output={}", out.display());
            let items = [
                Bound::item("mock".into(), None),
                Bound::item("other".into(), None),
            ];
            let mut req = Request {
                owner,
                at: POINT { x: 64, y: 60 },
                ..request(&items[0])
            };
            for (count, index, action) in [(0, 1, CreateDock), (2, 0, Collect)] {
                req.items = &items[..count];
                let mut policy = policy(&req)?;
                policy.live = true;
                policy.view = Arrangement::read(&crate::model::Desktop::default());
                let want = Some(Choice::Application(Action::Shelf(action)));
                for mode in Mode::ALL {
                    req.mode = mode;
                    let (shell, counts) = fixture(&req, &policy)?;
                    let list = Catalog::new(&req, &shell, &policy)?;
                    assert_eq!(
                        list.rows
                            .iter()
                            .filter(|row| row.forward_accelerators)
                            .count(),
                        1
                    );
                    let parent = list.rows.last().unwrap();
                    assert_eq!(parent.label, "桌面管理(&M)");
                    let child = parent
                        .children
                        .iter()
                        .position(|row| row.label == manager::SHELF_TITLE)
                        .unwrap();
                    let path = [list.rows.len() - 1, child, index];
                    let png = out.join(format!("{mode:?}-{action:?}"));
                    let load = |_| Err("不应打开扩展子菜单".into());
                    let selected = if crate::menu::presenter::Style::for_mode(mode).is_none() {
                        probe::grouped::drive(owner, &path, &png, || {
                            mirror::show(owner, req.at, &list.rows, &load)
                        })?
                    } else {
                        if count == 0 {
                            let style = presenter::Style::for_mode(mode).unwrap();
                            presenter::management::keyboard(owner, req.at, &list, style)?;
                        }
                        presenter::management::grouped(&req, &list.rows, &path, &png, &load)?
                    };
                    assert_eq!(Some(list.resolve(&shell, selected.unwrap())?), want);
                    assert_eq!(counts.calls.get(), 0);
                    println!("{mode:?} projected {path:?} selected={action:?} calls=0");
                }
                for complete in [false, true] {
                    let (shell, counts) = fixture(&req, &policy)?;
                    // The fixture ends with a shared separator. Only background
                    // requests have Display & Arrange and Refresh before Shelf.
                    let root = unsafe { GetMenuItemCount(Some(shell.popup.0)) };
                    let path = [root as usize, if count == 0 { 2 } else { 0 }, index];
                    let png = out.join(format!("raw-{complete}-{action:?}"));
                    let selected = probe::grouped::drive(owner, &path, &png, || {
                        shell
                            .track_inner(&req, Some(&policy), &|| Ok(()), complete)
                            .map_err(String::from)
                    })?;
                    assert_eq!(selected, want);
                    assert_eq!(counts.root.get(), 1); // no Shelf callback into the provider
                    assert_eq!(counts.calls.get(), 0);
                    println!("native complete={complete} {path:?} selected={action:?} calls=0");
                }
            }
            Ok(())
        })
    })
}
