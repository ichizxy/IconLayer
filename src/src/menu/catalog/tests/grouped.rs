//! Presentation preferences never rebind a command to a name or to a
//! synthetic folder. All real provider checks stop at verified selection.
use super::*;
use crate::settings::{self, MenuNode};
use std::path::Path;

#[test]
fn local_copy_requires_an_absent_shell_command() -> AppResult<()> {
    use crate::operations::Command::{Copy, Undo};
    crate::check::menus::private(|| {
        let item = Bound::item("fixture".into(), None);
        let mut req = request(&item);
        let scope = visibility::scope(req.items);
        let session = Session::new(false, false);
        let copy = visibility::standard(scope, "copy", "复制").key;
        let roots = std::slice::from_ref(&copy);
        let mut prefs = session.current();
        prefs.menu_organization = true;
        let folder = prefs.create_folder(scope, roots, None, "常用")?;
        prefs.move_node(scope, roots, &copy, Some(&folder), None)?;
        session.commit(prefs)?;
        let mut policy = policy(&req)?;
        // The application could copy. Only the provider's slot stands in
        // the way. Shell undo, in contrast, must not replace local history.
        policy.choices = vec![(Copy, true), (Undo, true)];
        let mut failures = vec![];
        for case in [
            "untitled",
            "long",
            "owner",
            "disabled",
            "duplicate",
            "bound",
            "absent",
        ] {
            let (mut shell, counts) = menu()?;
            shell.count = 11;
            unsafe {
                let root = shell.popup.0;
                AppendMenuW(root, MF_STRING, 11, w!("系统撤销")).map_err(error)?;
                match case {
                    "untitled" => AppendMenuW(root, MF_GRAYED, 9, w!("")),
                    "long" => AppendMenuW(root, MF_GRAYED, 9, &HSTRING::from("长".repeat(1100))),
                    "owner" => AppendMenuW(root, MF_OWNERDRAW | MF_GRAYED, 9, None),
                    "disabled" => AppendMenuW(root, MF_GRAYED, 9, w!("原始复制")),
                    "duplicate" => {
                        AppendMenuW(root, MF_GRAYED, 9, w!("")).map_err(error)?;
                        AppendMenuW(root, MF_STRING, 10, w!("另一复制"))
                    }
                    "bound" => AppendMenuW(root, MF_STRING, 9, w!("原始复制")),
                    _ => Ok(()),
                }
                .map_err(error)?;
            }
            if case != "absent" {
                let source = entries(&shell)?.into_iter().find(|e| e.id == 9).unwrap();
                assert_eq!(source.verb, Some("copy"));
                assert_eq!(source.enabled, case == "bound");
                if matches!(case, "untitled" | "long" | "owner") {
                    assert!(source.name.is_empty());
                }
            }
            for mode in Mode::ALL {
                req.mode = mode;
                let list = session.in_menu(|| Catalog::new(&req, &shell, &policy))?;
                let choice = Choice::Application(Action::File(Copy));
                let copy = list.choices.iter().position(|&c| c == choice);
                let key = presenter::management::folder_command(&list.rows, "Ctrl+C");
                let selectable = copy.is_some_and(|id| manager::enabled(&list.rows, id));
                let resolves = copy.is_some_and(|id| list.resolve(&shell, id) == Ok(choice));
                let allowed = matches!(case, "absent" | "bound");
                assert!(
                    list.choices
                        .contains(&Choice::Application(Action::File(Undo)))
                );
                println!(
                    "{case} {mode:?}: Ctrl+C={key:?} selectable={selectable} resolves={resolves}"
                );
                if (key.is_some(), selectable, resolves) != (allowed, allowed, allowed) {
                    failures.push((case, mode));
                }
                if allowed {
                    assert_eq!(key, copy);
                }
            }
            assert_eq!((counts.branch.get(), counts.calls.get()), (0, 0));
        }
        assert!(failures.is_empty(), "错误的复制绑定：{failures:?}");
        Ok(())
    })
}

#[test]
fn folders_keep_proofs_on_original_slots_and_ancestors() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("test".into(), None);
        let req = request(&item);
        let policy = policy(&req)?;
        let session = Session::new(false, false);
        let (mut shell, counts) = menu()?;
        shell.count = 13;
        branch_verb(shell.popup.0, 1, 13)?;
        unsafe {
            AppendMenuW(shell.popup.0, MF_STRING, 7, w!("数字扩展")).map_err(error)?;
            AppendMenuW(shell.popup.0, MF_STRING, 8, w!("其他")).map_err(error)?;
        }
        let scope = visibility::scope(req.items);
        let identities =
            visibility::identify(scope, &visibility::Path::default(), &entries(&shell)?);
        let key = |i: usize| identities[i].as_ref().unwrap().key.trim_start_matches('~');
        let roots: Vec<_> = identities
            .iter()
            .flatten()
            .map(|e| e.key.trim_start_matches('~').to_owned())
            .collect();
        let mut prefs = session.current();
        prefs.menu_organization = true;
        let tools = prefs.create_folder(scope, &roots, None, "A & B")?;
        let nested = prefs.create_folder(scope, &roots, Some(&tools), "解压")?;
        prefs.move_node(scope, &roots, key(1), Some(&nested), None)?;
        prefs.move_node(scope, &roots, key(6), Some(&tools), Some(&nested))?;
        prefs.move_node(scope, &roots, key(3), Some(&tools), None)?;
        prefs.move_node(scope, &roots, &tools, None, Some(key(2)))?;
        session.commit(prefs)?;
        session.in_menu(|| -> AppResult<()> {
            let mut list = Catalog::new(&req, &shell, &policy)?;
            let parent = &list.rows[0];
            assert!(parent.folder && parent.label == "A && B");
            // An old ordinal rule cannot move either anonymous sibling.
            assert_eq!(parent.children.len(), 2);
            let archive = parent.children[0].children[0].lazy.unwrap();
            let search = parent.children[1].command.unwrap();
            assert_eq!(counts.branch.get(), 0);
            let anonymous = list
                .rows
                .iter()
                .filter(|r| r.label == "数字扩展")
                .map(|r| r.command.unwrap())
                .collect::<Vec<_>>();
            assert_eq!(anonymous.len(), 2);
            let (other, repeated) = (anonymous[0], anonymous[1]);
            for (id, offset) in [(repeated, 6), (other, 0), (search, 1)] {
                assert_eq!(
                    list.resolve(&shell, id)?,
                    Choice::Native {
                        offset,
                        verb: "extension"
                    }
                );
            }
            let entries = list.load(archive, &req, &shell, &policy)?;
            let child = entries[0].command.unwrap();
            assert!(entries[0].checked && !entries[1].enabled);
            assert!(list.resolve(&shell, entries[1].command.unwrap()).is_err());
            assert_eq!(
                list.resolve(&shell, child)?,
                Choice::Native {
                    offset: 2,
                    verb: "extension"
                }
            );
            counts.changed.set(true);
            assert!(list.resolve(&shell, search).is_err());
            unsafe {
                let _ = EnableMenuItem(shell.popup.0, 1, MF_BYPOSITION | MF_DISABLED);
                AppendMenuW(shell.popup.0, MF_STRING, 7, w!("冲突")).map_err(error)?;
            }
            assert!(list.resolve(&shell, child).is_err());
            assert!(list.resolve(&shell, repeated).is_err());
            assert!(list.resolve(&shell, other).is_ok());
            drop(list);
            assert_eq!(
                (
                    counts.root.get(),
                    counts.branch.get(),
                    counts.closed.get(),
                    counts.calls.get()
                ),
                (1, 1, 2, 0)
            );
            Ok(())
        })
    })
}

fn fresh(req: &Request<'_>) -> AppResult<Native> {
    Native::query(
        req,
        shell::context(&[req.items[0].source.clone()], None, req.owner)?,
    )
}

// The installed Huorong commands have no verb. Use two distinct fixture
// verbs for the editable pair; exercise the installed pair separately.
fn editable_pair() -> AppResult<(Native, Rc<Counts>)> {
    let (mut shell, counts) = menu()?;
    shell.count = 13;
    unsafe {
        AppendMenuW(shell.popup.0, MF_STRING, 3, w!("火绒测试解压")).map_err(error)?;
        AppendMenuW(shell.popup.0, MF_STRING, 13, w!("火绒测试工具")).map_err(error)?;
    }
    Ok((shell, counts))
}

#[test]
#[ignore = "requires Huorong and 7-Zip; non-input desktop, generated folder, no invocation"]
fn private_organized_extensions() -> AppResult<()> {
    shellcheck::private("menu-groups", |req, out| {
        let scope = visibility::scope(req.items);
        let source = fresh(req)?;
        let policy = policy(req)?;
        let _catalog = Catalog::new(req, &source, &policy)?;
        let labels: Vec<_> = visibility::identify(
            scope,
            &visibility::Path::root(req.items),
            &entries(&source)?,
        )
        .into_iter()
        .flatten()
        .collect();
        let mut roots: Vec<_> = labels
            .iter()
            .filter(|e| e.persistent())
            .map(|e| e.key.clone())
            .collect();
        let huorong: Vec<_> = labels.iter().filter(|e| e.label.contains("火绒")).collect();
        println!("fixture={} real_huorong={}", out.display(), huorong.len());
        assert_eq!(huorong.len(), 2);
        assert!(huorong.iter().all(|e| !e.persistent()));
        let zip = labels
            .iter()
            .find(|e| e.label.to_ascii_lowercase().contains("7-zip"))
            .ok_or("缺少 7-Zip")?;
        let mut grouped = settings::Preferences {
            menu_organization: true,
            ..Default::default()
        };
        let (pair, _) = editable_pair()?;
        let pair: Vec<_> =
            visibility::identify(scope, &visibility::Path::root(req.items), &entries(&pair)?)
                .into_iter()
                .flatten()
                .filter(|e| e.label.contains("火绒"))
                .collect();
        assert_eq!(pair.len(), 2);
        assert_eq!(grouped.auto_group(scope, &pair)?, 1);
        roots.extend(pair.iter().map(|e| e.key.clone()));
        let tree = grouped.tree(scope, &roots);
        let id = tree
            .iter()
            .find_map(|n| match n {
                MenuNode::Folder {
                    key,
                    name,
                    children,
                } if name == "火绒" && children.len() == 2 => Some(key.clone()),
                _ => None,
            })
            .ok_or("未收纳火绒")?;
        let mut one = grouped.clone();
        one.hidden.insert((scope, pair[0].key.clone()));
        let mut hidden = grouped.clone();
        hidden.hidden.insert((scope, id.clone()));
        let mut restored = hidden.clone();
        restored.dissolve_folder(scope, &id)?;
        let mut nested = grouped.clone();
        for entry in huorong.into_iter().chain([labels
            .iter()
            .find(|e| e.label.to_ascii_lowercase().contains("everything"))
            .ok_or("缺少 Everything")?])
        {
            nested.hidden.insert((
                scope,
                entry.key.strip_prefix('~').ok_or("应为临时标识")?.into(),
            ));
        }
        let tools = nested.create_folder(scope, &roots, None, "常用")?;
        nested.move_node(scope, &roots, &tools, None, Some(&id))?;
        nested.move_node(scope, &roots, &zip.key, Some(&tools), None)?;
        let mut witness = grouped.clone();
        let copy = visibility::standard(scope, "copy", "复制").key;
        let tools = witness.create_folder(scope, &roots, None, "工作")?;
        witness.move_node(scope, &roots, &copy, Some(&tools), None)?;
        witness.move_node(scope, &roots, &tools, None, Some(&roots[0]))?;
        for (case, prefs) in [
            ("both", grouped),
            ("single", one),
            ("hidden", hidden),
            ("restored", restored),
            ("archive", nested),
            ("witness", witness),
        ] {
            Session::fixture(out.into()).commit(prefs.clone())?;
            let session = Session::fixture(out.into());
            assert_eq!(session.current().organization, prefs.organization);
            for mode in Mode::ALL {
                req.mode = mode;
                session.in_menu(|| inspect(req, out, case, &policy))?;
            }
        }
        Ok(())
    })
}

fn expected_path(
    rows: &[Row],
    case: &str,
    catalog: &Catalog,
    shell: &Native,
    policy: &files::Policy,
) -> AppResult<(Vec<usize>, Option<Choice>)> {
    let last = rows.len() - 1;
    assert!(rows[last].forward_accelerators);
    assert_eq!(rows.iter().filter(|r| r.forward_accelerators).count(), 1);
    assert!(
        !rows[0].separator()
            && !rows
                .windows(2)
                .any(|p| p[0].separator() && p[1].separator())
    );
    let group = rows.iter().position(|r| r.folder && r.label == "火绒");
    let loose: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.folder && r.label.contains("火绒"))
        .collect();
    let path;
    let mut expected = None;
    match case {
        "both" | "single" => {
            assert!(loose.is_empty());
            let i = group.ok_or("缺少火绒文件夹")?;
            let members = &rows[i].children;
            assert_eq!(members.len(), if case == "both" { 2 } else { 1 });
            for (n, row) in members.iter().enumerate() {
                assert!(row.enabled() && row.label.contains("火绒"));
                let choice = catalog.resolve(shell, row.command.unwrap())?;
                let Choice::Native { offset, .. } = choice else {
                    return Err(format!("未映射火绒命令 {choice:?}"));
                };
                files::guard(shell, offset, policy)?;
                let original = entries(shell)?
                    .into_iter()
                    .find(|r| r.offset == Some(offset))
                    .unwrap();
                assert!(row.label.starts_with(&original.name));
                assert_eq!(row.bitmap, original.bitmap);
                if n == 0 {
                    expected = Some(choice);
                }
            }
            path = vec![i, 0];
        }
        "restored" => {
            assert!(group.is_none() && loose.len() == 2);
            path = vec![loose[0].0];
            expected = Some(catalog.resolve(shell, loose[0].1.command.unwrap())?);
        }
        "hidden" => {
            assert!(group.is_none() && loose.is_empty());
            let full = rows[last]
                .children
                .iter()
                .position(|r| {
                    r.command
                        .is_some_and(|i| catalog.choices[i] == Choice::System)
                })
                .unwrap();
            path = vec![last, full];
            expected = Some(Choice::System);
        }
        "archive" => {
            let originals = entries(shell)?;
            for (tag, count) in [("火绒", 2), ("everything", 1)] {
                let matching: Vec<_> = rows
                    .iter()
                    .filter(|r| r.label.to_ascii_lowercase().contains(tag))
                    .collect();
                assert_eq!(matching.len(), count);
                for row in matching {
                    assert!(row.enabled());
                    let Choice::Native { offset, .. } =
                        catalog.resolve(shell, row.command.unwrap())?
                    else {
                        return Err(format!("{tag} 未映射为当前系统命令"));
                    };
                    files::guard(shell, offset, policy)?;
                    let source = originals.iter().find(|e| e.offset == Some(offset)).unwrap();
                    assert!(row.label.starts_with(&source.name));
                    assert_eq!(row.bitmap, source.bitmap);
                }
            }
            let i = rows
                .iter()
                .position(|r| r.folder && r.label == "常用")
                .unwrap();
            let sub = &rows[i].children[0];
            assert!(sub.label.to_ascii_lowercase().contains("7-zip") && sub.lazy.is_some());
            path = vec![i, 0];
        }
        _ => unreachable!(),
    }
    Ok((path, expected))
}

fn inspect(req: &Request<'_>, out: &Path, case: &str, policy: &files::Policy) -> AppResult<()> {
    assert!(settings::organized(visibility::scope(req.items)));
    let name = format!("{}-{case}", req.mode.name());
    if case == "witness" {
        return dispatch_copy_to_spy(req, out, &name);
    }
    let (shell, counts) = if case == "archive" {
        (fresh(req)?, None)
    } else {
        let (shell, counts) = editable_pair()?;
        (shell, Some(counts))
    };
    let mut catalog = Catalog::new(req, &shell, policy)?;
    let rows = std::mem::take(&mut catalog.rows);
    let (path, expected) = expected_path(&rows, case, &catalog, &shell, policy)?;
    let png = out.join(&name);
    let source = RefCell::new(&mut catalog);
    let loaded = RefCell::new(Vec::new());
    let load = |index| {
        if case != "archive" || !loaded.borrow().is_empty() {
            return Err("试图加载未计划的子菜单".into());
        }
        let children = source.borrow_mut().load(index, req, &shell, policy)?;
        loaded.borrow_mut().extend(
            children
                .iter()
                .filter(|r| r.enabled())
                .filter_map(|r| r.command),
        );
        Ok(children)
    };
    let selected = if crate::menu::presenter::Style::for_mode(req.mode).is_none() {
        probe::grouped::drive(req.owner, &path, &png, || {
            mirror::show(req.owner, req.at, &rows, &load)
        })?
    } else {
        presenter::management::grouped(req, &rows, &path, &png, &load)?
    };
    let resolved = selected.map(|i| catalog.resolve(&shell, i)).transpose()?;
    assert_eq!(resolved, expected);
    let mut verified = 0;
    for id in loaded.into_inner() {
        if let Choice::Native { offset, .. } = catalog.resolve(&shell, id)? {
            files::guard(&shell, offset, policy)?;
            verified += 1;
        }
    }
    assert_eq!(verified > 0, case == "archive");
    drop(catalog);
    drop(shell);
    if let Some(counts) = counts {
        assert_eq!(counts.calls.get(), 0);
    }
    if resolved == Some(Choice::System) {
        let complete = fresh(req)?;
        probe::exercise(
            req.owner,
            out,
            &format!("{}-complete", req.mode.name()),
            probe::Action::Cancel,
            || {
                assert_eq!(
                    complete.track_inner(req, Some(policy), &|| Ok(()), true)?,
                    None
                );
                Ok(())
            },
        )?;
        assert_eq!(
            entries(&complete)?
                .iter()
                .filter(|e| e.name.contains("火绒"))
                .count(),
            2
        );
    }
    println!("{name} path={path:?} choice={resolved:?} lazy_verified={verified} extension_calls=0");
    Ok(())
}

// Exercise the full production dispatch path. The only recipient is an
// in-process assertion, never Operations::execute or the clipboard.
fn dispatch_copy_to_spy(req: &Request<'_>, out: &Path, name: &str) -> AppResult<()> {
    let calls = Cell::new(0);
    let show = || {
        probe::drive(out, name, Some("copy"), None, || {
            req.show(
                Host {
                    preview: &shell::view::Preview::default(),
                    dialog_owner: req.owner,
                },
                &Operations::new(req.owner, false)?,
                Arrangement::default(),
                &|| Ok(()),
                |action, dir| {
                    assert_eq!(action, Action::File(crate::operations::Command::Copy));
                    assert_eq!(dir.source, req.dir.source);
                    calls.set(calls.get() + 1);
                    Ok(())
                },
            )
            .map_err(String::from)
        })
    };
    if crate::menu::presenter::Style::for_mode(req.mode).is_none() {
        probe::grouped::drive(req.owner, &[0, 0], &out.join(name), show)?;
    } else {
        show()?;
    }
    assert_eq!(calls.get(), 1);
    println!("{name} copy_spy=1 clipboard_actions=0 extension_calls=0");
    Ok(())
}
