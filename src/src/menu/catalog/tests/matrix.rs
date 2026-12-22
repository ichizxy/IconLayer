//! Synthetic selection notifications/tokens; real session validation and COM
//! dispatch to a recorder. No popup tracking or installed Shell providers.
use super::*;
use crate::settings::MenuScope;

#[derive(Clone, Copy, Debug)]
enum Outcome {
    Dispatch,
    Cancel,
    Disable,
}

fn exercise(req: &Request<'_>, organize: bool, outcome: Outcome) -> AppResult<()> {
    let (shell, counts) = menu()?;
    counts.accept.set(true);
    let root = shell.popup.0;
    let id = FIRST + 1;
    let entry = entries(&shell)?.into_iter().find(|e| e.id == id).unwrap();
    assert!(entry.name.contains("Everything") && entry.enabled);
    let disable = || {
        if matches!(outcome, Outcome::Disable) {
            assert_eq!(
                unsafe { EnableMenuItem(root, id, MF_BYCOMMAND | MF_GRAYED) }.0,
                0
            );
        }
    };
    let selected = if req.mode == Mode::Native && !organize {
        let selection = original::Selection::new(&shell, None)?;
        selection.selected(WPARAM(id as _), LPARAM(root.0 as _));
        disable();
        selection.resolve(&shell, id)
    } else {
        let policy = files::Policy::shell(Arrangement::default());
        let list = Catalog::session(req, &shell, &policy)?;
        let row = if organize {
            assert!(!list.rows.iter().any(|r| r.label.contains("Everything")));
            let folder = list.rows.iter().find(|r| r.folder).unwrap();
            assert!(folder.enabled);
            let [child] = folder.children.as_slice() else {
                panic!("expected one moved command")
            };
            assert_eq!(
                child.label,
                format!("查找{:?}", visibility::scope(req.items))
            );
            child
        } else {
            assert!(!list.rows.iter().any(|r| r.folder));
            list.rows
                .iter()
                .find(|r| r.label.contains("Everything"))
                .unwrap()
        };
        assert!(row.enabled);
        let token = row.command.unwrap();
        assert!(matches!(
            list.choices[token],
            Choice::Native { offset: 1, .. }
        ));
        disable();
        list.finish(&shell, token)
    };
    if matches!(outcome, Outcome::Disable) {
        assert!(selected.is_err());
        assert_eq!(counts.calls.get(), 0);
        return Ok(());
    }
    let selected = selected?;
    let original::Pick::Shell(command) = &selected else {
        panic!("expected Shell command")
    };
    assert_eq!(command.offset, 1);
    assert_eq!(command.verb.as_deref(), Some("vendor.search"));
    let dispatch = matches!(outcome, Outcome::Dispatch);
    let mut report = Report::default();
    req.finish_session(
        shell,
        dispatch.then_some(selected),
        crate::menu::original::CommandHost {
            dialog_owner: req.owner,
            operations: &Operations::new(req.owner, false)?,
            arrangement: &Arrangement::default(),
        },
        &|| Ok(()),
        |_, _| panic!("unexpected host dispatch"),
        &mut report,
    )?;
    assert_eq!(counts.calls.get(), u32::from(dispatch));
    assert_eq!(report.count as u32, counts.calls.get());
    assert_eq!(counts.last.take().is_some(), dispatch);
    Ok(())
}

#[test]
fn session_matrix() -> AppResult<()> {
    crate::check::menus::private(|| {
        let out = crate::fixture::fresh_dir("matrix8")?;
        let dir = Bound::directory(&out)?;
        let file = create::in_directory(create::Kind::Text("txt"), &dir)?;
        let groups = [
            vec![],
            vec![file.clone()],
            vec![dir.clone()],
            vec![file, dir.clone()],
            vec![Bound::item(
                format!("::{{{CLSID_RecycleBin:?}}}").into(),
                None,
            )],
            vec![Bound::item(
                "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into(),
                None,
            )],
        ];
        let session = Session::new(false, false);
        let mut prefs = session.current();
        for scope in MenuScope::ALL {
            let key = visibility::standard(scope, "vendor.search", "").key;
            let roots = std::slice::from_ref(&key);
            let folder = prefs.create_folder(scope, roots, None, "常用")?;
            prefs.move_node(scope, roots, &key, Some(&folder), None)?;
            prefs.set_menu_style(scope, &key, Some(&format!("查找{scope:?}")), None)?;
        }
        assert_eq!(MenuScope::ALL.len(), groups.len());
        for organize in [true, false] {
            prefs.menu_organization = organize;
            session.commit(prefs.clone())?;
            for (scope, items) in MenuScope::ALL.into_iter().zip(&groups) {
                assert_eq!(scope, visibility::scope(items));
                for mode in Mode::ALL {
                    let req = Request {
                        items,
                        mode,
                        ..request(&dir)
                    };
                    for outcome in [Outcome::Dispatch, Outcome::Cancel, Outcome::Disable] {
                        println!("{mode:?} organize={organize} {scope:?} recorder={outcome:?}");
                        session.in_menu(|| exercise(&req, organize, outcome))?;
                    }
                }
            }
        }
        Ok(())
    })
}
