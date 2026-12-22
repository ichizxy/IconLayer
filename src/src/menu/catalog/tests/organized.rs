//! Isolated desktop, inert provider and recording launch boundary only.
use super::*;
use crate::settings::{MenuScope, Preferences};
use desktop_settings::{MenuIcon, UserAction};
use std::{fs, path::Path};

fn group_rules(
    prefs: &mut Preferences,
    scope: MenuScope,
    verb: &str,
    name: &str,
    out: &Path,
) -> AppResult<()> {
    let key = visibility::standard(scope, verb, "").key;
    let roots = std::slice::from_ref(&key);
    let folder = prefs.create_folder(scope, roots, None, "常用工具")?;
    prefs.move_node(scope, roots, &key, Some(&folder), None)?;
    prefs.set_menu_style(scope, &key, Some(name), Some(MenuIcon::Star))?;
    prefs.add_user(scope, roots, Some(&folder), "", UserAction::Separator)?;
    prefs.add_user(
        scope,
        roots,
        Some(&folder),
        "样本目录",
        UserAction::Folder(out.display().to_string()),
    )?;
    Ok(())
}

fn portable(out: &Path) -> AppResult<()> {
    let path = out.join("sample");
    fs::create_dir(&path).map_err(|e| e.to_string())?;
    let mut prefs = Preferences {
        menu_organization: true,
        ..Default::default()
    };
    group_rules(&mut prefs, MenuScope::Desktop, "refresh", "刷新桌面", &path)?;
    let config = out.join("config");
    fs::create_dir(&config).map_err(|e| e.to_string())?;
    fs::write(
        config.join("settings.txt"),
        desktop_settings::codec::encode(&prefs)?,
    )
    .map_err(|e| e.to_string())
}

#[test]
fn private_organized_session() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        shellcheck::with_owner("Rules", |owner| {
            let out = crate::fixture::fresh_dir("organized-session")?;
            println!("organized-session={}", out.display());
            portable(&out)?;
            let item = Bound::item("mock".into(), None);
            let mut req = Request {
                owner,
                at: POINT { x: 60, y: 60 },
                ..request(&item)
            };
            let policy = files::Policy::shell(Arrangement::default());
            let scope = visibility::scope(req.items);
            let session = Session::new(false, false);
            let mut prefs = session.current();
            prefs.menu_organization = true;
            group_rules(&mut prefs, scope, "vendor.search", "搜索文件", &out)?;
            session.commit(prefs)?;
            for mode in Mode::ALL {
                req.mode = mode;
                session.in_menu(|| -> AppResult<()> {
                    let (shell, counts) = menu()?;
                    let mut list = Catalog::session(&req, &shell, &policy)?;
                    let rows = std::mem::take(&mut list.rows);
                    let dest = rows.iter().position(|r| r.folder).unwrap();
                    let children = &rows[dest].children;
                    assert_eq!(children.len(), 3);
                    assert_eq!(children[0].label, "搜索文件");
                    assert!(!children[0].bitmap.is_invalid());
                    assert!(children[1].separator());
                    assert_eq!(children[2].label, "样本目录");
                    let path = [dest, 0];
                    let png = out.join(format!("rules-{}", mode.name()));
                    let load = |_| Err("预料之外的动态子菜单".into());
                    let selected = if mode == Mode::Native {
                        probe::grouped::drive(owner, &path, &png, || {
                            mirror::show(owner, req.at, &rows, &load)
                        })?
                    } else {
                        presenter::management::grouped(&req, &rows, &path, &png, &load)?
                    }
                    .ok_or("未选择命令")?;
                    let original::Pick::Shell(command) = list.finish(&shell, selected)? else {
                        panic!("未返回原始命令")
                    };
                    assert_eq!(command.offset, 1);
                    assert_eq!(counts.calls.get(), 0);
                    Ok(())
                })?;
            }
            Ok(())
        })
    })
}

#[test]
fn private_refresh_navigation() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        shellcheck::with_owner("RefreshNavigation", |owner| {
            let scope = MenuScope::Desktop;
            let key = visibility::standard(scope, "refresh", "").key;
            let roots = std::slice::from_ref(&key);
            let session = Session::new(false, false);
            let mut prefs = session.current();
            let tools = prefs.create_folder(scope, roots, None, "常用工具")?;
            let nested = prefs.create_folder(scope, roots, Some(&tools), "更多")?;
            prefs.move_node(scope, roots, &key, Some(&nested), None)?;
            prefs.set_menu_style(scope, &key, Some("刷新桌面"), None)?;
            let at = POINT { x: 60, y: 60 };
            for organized in [false, true] {
                prefs.menu_organization = organized;
                session.commit(prefs.clone())?;
                session.in_menu(|| -> AppResult<()> {
                    // Exercise the real rule projection and both popup loops,
                    // but never hand the selected token to a dispatcher.
                    let mut catalog = Catalog::default();
                    let mut source = organization::Rows::default();
                    source.push(key.clone(), catalog.app("刷新", "", Action::Refresh));
                    let rows = source.finish(true, scope, &mut catalog, owner, false);
                    let path: &[usize] = if organized {
                        assert_eq!(rows[0].label, "常用工具");
                        let more = &rows[0].children[0];
                        assert_eq!(more.label, "更多");
                        assert_eq!(more.children[0].label, "刷新桌面");
                        &[0, 0, 0]
                    } else {
                        assert_eq!(rows[0].label, "刷新");
                        &[0]
                    };
                    for mode in Mode::ALL {
                        for cancel in [true, false] {
                            let selected = if let Some(style) = presenter::Style::for_mode(mode) {
                                presenter::management::round_trip(
                                    owner, at, style, &rows, path, cancel,
                                )?
                            } else {
                                let positions = if cancel {
                                    &path[..path.len() - 1]
                                } else {
                                    path
                                };
                                probe::grouped::drive_with_capture(
                                    owner,
                                    positions,
                                    None,
                                    false,
                                    organized,
                                    || {
                                        mirror::show(owner, at, &rows, &|_| {
                                            Err("非预期的动态分支".into())
                                        })
                                    },
                                )?
                            };
                            assert_eq!(
                                selected.map(|i| catalog.choices[i]),
                                (!cancel).then_some(Choice::Application(Action::Refresh))
                            );
                        }
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })
    })
}

#[test]
fn user_actions_are_session_local_and_paused_for_every_scope() -> AppResult<()> {
    crate::check::menus::private(|| {
        let out = crate::fixture::fresh_dir("organized-scope")?;
        let dir = Bound::directory(&out)?;
        let file = create::in_directory(create::Kind::Text("txt"), &dir)?;
        let bin = Bound::item(format!("::{{{CLSID_RecycleBin:?}}}").into(), None);
        let other = Bound::item("mock".into(), None);
        let session = Session::new(false, false);
        let mut prefs = session.current();
        let groups = [
            vec![],
            vec![file.clone()],
            vec![dir.clone()],
            vec![file, dir.clone()],
            vec![bin],
            vec![other],
        ];
        for scope in MenuScope::ALL {
            group_rules(
                &mut prefs,
                scope,
                "vendor.search",
                &format!("{scope:?}"),
                &out,
            )?;
            let empty = prefs.create_folder(scope, &[], None, "空组")?;
            for _ in 0..2 {
                prefs.add_user(scope, &[], Some(&empty), "", UserAction::Separator)?;
                prefs.add_user(scope, &[], None, "", UserAction::Separator)?;
            }
        }
        for enabled in [true, false] {
            prefs.menu_organization = enabled;
            session.commit(prefs.clone())?;
            for (scope, items) in MenuScope::ALL.into_iter().zip(&groups) {
                assert_eq!(scope, visibility::scope(items));
                for mode in Mode::ALL {
                    for layer in [false, true] {
                        let req = Request {
                            mode,
                            items,
                            layer,
                            ..request(&dir)
                        };
                        session.in_menu(|| -> AppResult<()> {
                            let (shell, counts) = menu()?;
                            let list = if layer {
                                Catalog::session(
                                    &req,
                                    &shell,
                                    &files::Policy::shell(Arrangement::default()),
                                )?
                            } else {
                                Catalog::new(&req, &shell, &policy(&req)?)?
                            };
                            assert!(
                                !list
                                    .rows
                                    .windows(2)
                                    .any(|pair| pair.iter().all(Row::separator))
                            );
                            assert!(!list.rows.iter().any(|r| r.label == "空组"));
                            if enabled {
                                let folder = list.rows.iter().find(|r| r.folder).unwrap();
                                assert_eq!(folder.children[0].label, format!("{scope:?}"));
                                let row = &folder.children[2];
                                assert_eq!(row.enabled, layer);
                                if layer {
                                    let id = row.command.unwrap();
                                    let original::Pick::User(action) = list.finish(&shell, id)?
                                    else {
                                        panic!()
                                    };
                                    assert_eq!(
                                        action,
                                        UserAction::Folder(out.display().to_string())
                                    );
                                }
                            } else {
                                assert!(!list.rows.iter().any(|r| r.folder));
                                assert!(list.rows.iter().any(|r| r.label.contains("Everything")));
                                assert!(!list.choices.iter().any(|c| matches!(c, Choice::User(_))));
                            }
                            assert_eq!(counts.calls.get(), 0);
                            Ok(())
                        })?;
                    }
                }
            }
        }
        Ok(())
    })
}

#[test]
#[ignore = "observe installed providers on a private desktop; no invocation"]
fn installed_identity_evidence() -> AppResult<()> {
    shellcheck::private("menu-identities", |req, _| {
        let shell = Native::query(
            req,
            shell::context(&[req.items[0].source.clone()], None, req.owner)?,
        )?;
        let policy = files::Policy::shell(Arrangement::default());
        let list = Catalog::session(req, &shell, &policy)?;
        let items = entries(&shell)?;
        let labels = visibility::identify(
            visibility::scope(req.items),
            &visibility::Path::root(req.items),
            &items,
        );
        for tag in ["7-zip", "火绒", "everything"] {
            let mut observed = 0;
            for (entry, item) in labels.iter().zip(&items) {
                let Some(entry) = entry
                    .as_ref()
                    .filter(|e| e.label.to_ascii_lowercase().contains(tag))
                else {
                    continue;
                };
                observed += 1;
                println!(
                    "{tag}: verb={} branch={} persistent={} visible={} dispatch=0",
                    item.raw.is_some(),
                    !item.child.is_invalid(),
                    entry.persistent(),
                    list.rows
                        .iter()
                        .any(|r| r.label.to_ascii_lowercase().contains(tag))
                );
            }
            println!("{tag}: count={observed}");
        }
        Ok(())
    })
}
