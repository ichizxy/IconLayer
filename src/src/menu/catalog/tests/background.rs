//! Inert background provider. No clipboard or Shell command dispatch.
use super::*;
mod fixed;
use crate::{
    model::LayoutAction,
    operations::Command::{Redo, Undo},
    settings::MenuScope,
};

#[implement(IContextMenu)]
struct Background(Rc<Verbs>);

struct Verbs {
    ansi: Cell<&'static [u8]>,
    wide: Cell<Option<&'static [u16]>>,
    calls: Cell<usize>,
}

impl IContextMenu_Impl for Background_Impl {
    fn QueryContextMenu(&self, menu: HMENU, _: u32, first: u32, _: u32, _: u32) -> HRESULT {
        unsafe {
            for (i, label) in [w!("搜索工具"), w!("系统撤销"), w!("系统重做")]
                .into_iter()
                .enumerate()
            {
                if let Err(e) = AppendMenuW(menu, MF_STRING, first as usize + i, label) {
                    return e.code();
                }
            }
        }
        HRESULT(3)
    }
    fn InvokeCommand(&self, _: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        self.0.calls.set(self.0.calls.get() + 1);
        Err(E_NOTIMPL.into())
    }
    fn GetCommandString(
        &self,
        offset: usize,
        kind: u32,
        _: *const u32,
        dst: PSTR,
        cap: u32,
    ) -> windows::core::Result<()> {
        if kind == GCS_VERBW
            && offset == 0
            && let Some(word) = self.0.wide.get()
        {
            assert!(word.len() <= cap as usize);
            unsafe { std::ptr::copy_nonoverlapping(word.as_ptr(), dst.0.cast(), word.len()) };
            return Ok(());
        }
        let bytes = match (kind, offset) {
            (GCS_VERBA, 0) => self.0.ansi.get(),
            (GCS_VERBA, 1) => b"Undo\0",
            (GCS_VERBA, 2) => b"ReDo\0",
            (GCS_VERBA, 3) => b"Vendor.Other\0",
            _ => return Err(E_NOTIMPL.into()),
        };
        assert!(bytes.len() <= cap as usize);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.0, bytes.len()) };
        Ok(())
    }
}

fn background(req: &Request<'_>, policy: &files::Policy) -> AppResult<(Native, Rc<Verbs>)> {
    let verbs = Rc::new(Verbs {
        ansi: Cell::new(b"Vendor.Search-2\0"),
        wide: Cell::new(None),
        calls: Cell::new(0),
    });
    let mut shell = Native::query(req, Background(verbs.clone()).into())?;
    let layout = layout::Layout::attach(&shell, false, true)?;
    layout.configure(&policy.view)?;
    shell.layout = Some(Rc::new(layout));
    Ok((shell, verbs))
}

fn history(req: &Request<'_>) -> AppResult<files::Policy> {
    let ops = Operations::new(req.owner, false)?;
    let mut view = Arrangement::read(&crate::model::Desktop::default());
    view.undo = true;
    view.redo = true;
    Ok(files::Policy::new(req, &ops, view))
}

#[test]
fn file_history_names_only_supported_local_actions() -> AppResult<()> {
    use crate::operations::Command::*;
    let dir = Bound::item("mock".into(), None);
    let req = Request {
        items: &[],
        ..request(&dir)
    };
    for (kind, noun) in [
        (Rename, "重命名"),
        (Cut, "移动"),
        (Copy, "复制"),
        (PasteLink, "粘贴快捷方式"),
        (Recycle, "移入回收站"),
        (Paste, "粘贴"),
    ] {
        for cmd in [Undo, Redo] {
            let mut policy = policy(&req)?;
            policy.offer_history(|direction| (direction == cmd).then_some(kind));
            assert_eq!(policy.history(), Some(cmd));
            let title = if cmd == Undo {
                format!("撤销{noun}(&U)\tCtrl+Z")
            } else {
                format!("重做{noun}(&D)\tCtrl+Y")
            };
            assert_eq!(policy.title(cmd), title);
            assert_eq!(policy.replacement_enabled(cmd, true), None);
        }
    }
    for kind in [None, Some(Permanent), Some(Undo), Some(Redo)] {
        let mut policy = policy(&req)?;
        policy.offer_history(|_| kind);
        assert!(policy.history().is_none());
    }
    for mut policy in [policy(&request(&dir))?, history(&req)?] {
        policy.offer_history(|_| Some(Copy));
        assert!(policy.history().is_none());
    }
    Ok(())
}

#[test]
fn disabled_slots_keep_the_same_owner_in_projected_and_native_menus() -> AppResult<()> {
    use crate::operations::Command::{Cut, Paste, PasteLink};
    crate::check::menus::private(|| {
        let dir = Bound::item("mock".into(), None);
        for (cmd, verb) in [
            (Cut, b"Cut\0".as_slice()),
            (Paste, b"Paste\0"),
            (PasteLink, b"PasteLink\0"),
        ] {
            let mut req = request(&dir);
            if cmd != Cut {
                req.items = &[];
            }
            for available in [false, true] {
                let mut policy = policy(&req)?;
                policy.choices = vec![(cmd, available)];
                let verbs = Rc::new(Verbs {
                    ansi: Cell::new(verb),
                    wide: Cell::new(None),
                    calls: Cell::new(0),
                });
                let shell = Native::query(&req, Background(verbs.clone()).into())?;
                unsafe {
                    let _ = EnableMenuItem(shell.popup.0, FIRST, MF_BYCOMMAND | MF_GRAYED);
                }
                assert!(!entries(&shell)?[0].enabled);
                let enabled = available && cmd != Cut;
                let choice = Choice::Application(Action::File(cmd));
                let list = Catalog::new(&req, &shell, &policy)?;
                let index = list.choices.iter().position(|&c| c == choice).unwrap();
                assert_eq!(manager::enabled(&list.rows, index), enabled);
                if enabled {
                    assert_eq!(list.resolve(&shell, index)?, choice);
                    verbs.ansi.set(b"Vendor.Other\0");
                    assert!(list.resolve(&shell, index).is_err());
                    verbs.ansi.set(verb);
                }
                drop(list);
                let controls = files::Session::attach(&shell, &policy, req.items.is_empty())?;
                assert_eq!(controls.id(cmd), Some(FIRST));
                assert_eq!(entries(&shell)?[0].enabled, enabled);
                assert_eq!(shell.selected(0, Some(&controls), None)?, None);
                let select = || shell.selected(FIRST, Some(&controls), None);
                if enabled {
                    assert_eq!(select()?, Some(choice));
                    verbs.ansi.set(b"Vendor.Other\0");
                }
                assert!(select().is_err());
                assert_eq!(verbs.calls.get(), 0);
            }
        }
        Ok(())
    })
}

#[test]
fn legacy_verb_requires_one_complete_ascii_token() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = Bound::item("mock".into(), None);
        let req = Request {
            items: &[],
            ..request(&dir)
        };
        let (shell, verbs) = background(&req, &policy(&req)?)?;
        let read = || canonical(&shell.context, 0);
        assert_eq!(read().as_deref(), Some("vendor.search-2"));
        for bad in [
            b"".as_slice(),
            b"\0",
            b"Vendor",
            b"vendor\0undo\0",
            b"\xff\0",
            b"Vendor search\0",
            b"\tundo\0",
            b"123\0",
            b"u\0n\0d\0o\0\0\0",
        ] {
            verbs.ansi.set(bad);
            assert_eq!(read(), None, "{bad:?}");
        }
        verbs.ansi.set(b"Vendor.Action\0");
        verbs.wide.set(Some(&[0]));
        assert_eq!(read().as_deref(), Some("vendor.action"));
        verbs.wide.set(Some(&[0xd800, 0]));
        assert_eq!(read(), None);
        verbs.wide.set(Some(&[85, 110, 100, 111, 0]));
        assert_eq!(read().as_deref(), Some("undo"));
        assert_eq!(verbs.calls.get(), 0);
        Ok(())
    })
}

#[test]
fn legacy_background_binding_cannot_be_reassigned_or_bypass_policy() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = Bound::item("mock".into(), None);
        let mut req = Request {
            items: &[],
            ..request(&dir)
        };
        let policy = policy(&req)?;
        for mode in Mode::ALL {
            req.mode = mode;
            let (shell, verbs) = background(&req, &policy)?;
            let list = Catalog::new(&req, &shell, &policy)?;
            let cmd = list.rows[0].command.unwrap();
            assert!(matches!(
                list.resolve(&shell, cmd)?,
                Choice::Native { offset: 0, .. }
            ));
            files::guard(&shell, 0, &policy)?;
            verbs.ansi.set(b"Vendor.Other\0");
            assert!(list.resolve(&shell, cmd).is_err());
            assert!(files::guard(&shell, 0, &policy).is_err());
            assert_eq!(verbs.calls.get(), 0);
        }
        for complete in [false, true] {
            let (shell, verbs) = background(&req, &policy)?;
            let controls = files::Session::attach(&shell, &policy, true)?;
            let group = manager::Group::attach(&shell, &req, Some(&policy), complete)?;
            let selected = || shell.selected(FIRST, Some(&controls), Some(group));
            assert!(matches!(
                selected()?,
                Some(Choice::Native { offset: 0, .. })
            ));
            files::guard(&shell, 0, &policy)?;
            for bad in [
                b"Vendor.Other\0".as_slice(),
                b"\0",
                b"Undo\0",
                b"redo\0",
                b"Delete\0",
                b"Paste\0",
                b"EmptyRecycleBin\0",
                b"DeletePermanently\0",
            ] {
                verbs.ansi.set(bad);
                assert!(files::guard(&shell, 0, &policy).is_err());
            }
            verbs.ansi.set(b"Vendor.Search-2\0");
            unsafe { AppendMenuW(shell.popup.0, MF_STRING, FIRST as _, w!("重复")) }
                .map_err(error)?;
            assert!(selected().is_err());
            assert!(files::guard(&shell, 0, &policy).is_err());
            assert_eq!(verbs.calls.get(), 0);
        }
        Ok(())
    })
}

#[test]
fn old_ansi_placements_upgrade_only_for_unambiguous_rows() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = Bound::item("mock".into(), None);
        let mut req = Request {
            items: &[],
            ..request(&dir)
        };
        let policy = policy(&req)?;
        let scope = MenuScope::Desktop;
        let (sample, _) = background(&req, &policy)?;
        let mut old = entries(&sample)?;
        // Simulate the old W-only query. This is the actual v1 fallback
        // semantic, not a handcrafted new canonical key.
        for e in &mut old {
            e.raw = None;
            e.verb = None;
            e.ansi = false;
        }
        let before = visibility::identify(scope, &visibility::Path::default(), &old);
        let anonymous = before[0].as_ref().unwrap();
        assert!(!anonymous.persistent());
        let key = "k23340747cb1a9228".to_owned();
        assert_eq!(anonymous.key, format!("~{key}"));
        assert_eq!(key, visibility::standard(scope, "leaf:搜索工具", "").key);
        let current = visibility::standard(scope, "vendor.search-2", "").key;
        for mode in Mode::ALL {
            req.mode = mode;
            for case in ["hidden", "group", "ambiguous"] {
                let root = crate::fixture::fresh_dir("ansi-v1")?;
                let session = Session::fixture(root.clone());
                let mut prefs = session.current();
                prefs.menu_organization = true;
                let roots = std::slice::from_ref(&key);
                let group = prefs.create_folder(scope, roots, None, "工具")?;
                prefs.move_node(scope, roots, &key, Some(&group), None)?;
                if case != "group" {
                    prefs.hidden.insert((scope, key.clone()));
                }
                session.commit(prefs.clone())?;
                let session = Session::fixture(root.clone());
                let (mut shell, verbs) = background(&req, &policy)?;
                if case == "ambiguous" {
                    shell.count = 4;
                    unsafe { AppendMenuW(shell.popup.0, MF_STRING, 4, w!("搜索工具")) }
                        .map_err(error)?;
                }
                let list = session.in_menu(|| Catalog::new(&req, &shell, &policy))?;
                let folder = list.rows.iter().find(|r| r.folder);
                assert_eq!(folder.is_some(), case == "group");
                assert_eq!(
                    list.rows.iter().filter(|r| r.label == "搜索工具").count(),
                    if case == "ambiguous" { 2 } else { 0 }
                );
                let next = session.current();
                if case == "ambiguous" {
                    assert_eq!(next, prefs);
                } else {
                    assert_eq!(
                        next.hidden.contains(&(scope, current.clone())),
                        case == "hidden"
                    );
                    assert!(!next.hidden.contains(&(scope, key.clone())));
                    assert_ne!(next.organization, prefs.organization);
                    session.commit(next.clone())?;
                    assert_eq!(Session::fixture(root).current(), next);
                }
                if let Some(row) = folder {
                    let id = row.children[0].command.unwrap();
                    assert_eq!(
                        list.resolve(&shell, id)?,
                        Choice::Native {
                            offset: 0,
                            verb: "extension"
                        }
                    );
                    verbs.ansi.set(b"Vendor.Other\0");
                    assert!(list.resolve(&shell, id).is_err());
                }
                assert_eq!(verbs.calls.get(), 0);
            }
            println!("{mode:?}: v1 ANSI hide / group / ambiguity / changed verb=pass");
        }
        Ok(())
    })
}

#[test]
fn file_placement_and_management_visibility_survive_either_history_order() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = Bound::item("mock".into(), None);
        let mut req = Request {
            items: &[],
            ..request(&dir)
        };
        let mut file = policy(&req)?;
        file.offer_history(|cmd| (cmd == Undo).then_some(crate::operations::Command::Copy));
        let mut layout = history(&req)?;
        layout.view.redo = false;
        let scope = MenuScope::Desktop;
        let [(old, file_key, layout_key), _] = crate::menu::history_keys();
        let roots = std::slice::from_ref(&old);
        for mode in Mode::ALL {
            req.mode = mode;
            for hidden in [None, Some(&file_key), Some(&layout_key)] {
                let session = Session::new(false, false);
                let mut prefs = session.current();
                prefs.menu_organization = true;
                let dest = prefs.create_folder(scope, roots, None, "工具")?;
                prefs.move_node(scope, roots, &old, Some(&dest), None)?;
                if let Some(key) = hidden {
                    prefs.hidden.insert((scope, key.clone()));
                }
                session.commit(prefs)?;
                for is_file in [true, false, true] {
                    let policy = if is_file { &file } else { &layout };
                    let (shell, verbs) = background(&req, policy)?;
                    let list = session.in_menu(|| Catalog::new(&req, &shell, policy))?;
                    let grouped = presenter::management::folder_command(&list.rows, "Ctrl+Z");
                    let managed = Row::forwarded(&list.rows, "Ctrl+Z");
                    assert_eq!(grouped.is_some(), is_file && hidden != Some(&file_key));
                    assert_eq!(managed.is_some(), !is_file && hidden != Some(&layout_key));
                    if let Some(id) = grouped {
                        assert_eq!(
                            list.resolve(&shell, id)?,
                            Choice::Application(Action::File(Undo))
                        );
                    }
                    if let Some((group, item)) = managed {
                        let id = list.rows[group].children[item].command.unwrap();
                        assert_eq!(
                            list.resolve(&shell, id)?,
                            Choice::Application(Action::Layout(LayoutAction::Undo))
                        );
                    }
                    assert_eq!(verbs.calls.get(), 0);
                }
            }
            println!("{mode:?}: Ctrl+Z file → layout → file, placement and independent masks=pass");
        }
        Ok(())
    })
}

#[test]
fn layout_and_file_history_have_distinct_owners_and_keep_visibility_keys() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = Bound::item("mock".into(), None);
        let mut req = Request {
            items: &[],
            ..request(&dir)
        };
        let mut policy = history(&req)?;
        assert!(policy.history().is_none());
        policy.view.redo = false;
        policy.offer_history(|cmd| (cmd == Redo).then_some(crate::operations::Command::Cut));
        let scope = MenuScope::Desktop;
        let key = |verb| visibility::standard(scope, verb, "").key;
        let session = Session::new(false, false);
        for hidden in [false, true] {
            let mut prefs = session.current();
            prefs.menu_organization = true;
            if hidden {
                prefs.hidden.insert((scope, key("undo")));
                prefs.hidden.insert((scope, key("vendor.search-2")));
            }
            session.commit(prefs)?;
            session.in_menu(|| -> AppResult<()> {
                for mode in Mode::ALL {
                    req.mode = mode;
                    let (shell, verbs) = background(&req, &policy)?;
                    let list = Catalog::new(&req, &shell, &policy)?;
                    assert!(
                        !list
                            .rows
                            .iter()
                            .any(|r| r.label.contains("布局") || r.label.contains("系统"))
                    );
                    assert_eq!(list.rows.iter().any(|r| r.label == "搜索工具"), !hidden);
                    let root = list
                        .rows
                        .iter()
                        .find(|r| r.accelerator == "Ctrl+Y")
                        .unwrap();
                    assert_eq!(root.label, "重做移动(&D)\tCtrl+Y");
                    assert_eq!(
                        list.resolve(&shell, root.command.unwrap())?,
                        Choice::Application(Action::File(Redo))
                    );
                    let manage = list.rows.last().unwrap();
                    assert_eq!(manage.label, "桌面管理(&M)");
                    assert_eq!(
                        manage
                            .children
                            .iter()
                            .filter(|r| r.accelerator == "Ctrl+Z")
                            .count(),
                        usize::from(!hidden)
                    );
                    assert_eq!(Row::forwarded(&list.rows, "Ctrl+Z").is_some(), !hidden);
                    assert_eq!(Row::forwarded(&list.rows, "Ctrl+Y"), None);
                    assert!(
                        !list
                            .choices
                            .contains(&Choice::Application(Action::File(Undo)))
                    );
                    assert_eq!(verbs.calls.get(), 0);
                }
                for complete in [false, true] {
                    let (shell, verbs) = background(&req, &policy)?;
                    let controls = files::Session::attach(&shell, &policy, true)?;
                    let group = manager::Group::attach(&shell, &req, Some(&policy), complete)?;
                    let root = shell.popup.0;
                    let mut filter = Filter::new(&req, &shell, group.menu, &controls, &policy);
                    if !complete {
                        filter.init(root)?;
                    }
                    let top = entries(&shell)?;
                    assert_eq!(top.iter().filter(|row| row.child == group.menu).count(), 1);
                    assert_eq!(top.iter().any(|row| row.id == FIRST), complete || !hidden);
                    assert!(
                        !top.iter()
                            .any(|row| row.name.contains("布局") || row.name.contains("系统"))
                    );
                    assert_eq!(controls.id(Undo), None);
                    let file = controls.id(Redo).unwrap();
                    assert!(
                        top.iter()
                            .any(|row| row.id == file && row.name == "重做移动(&D)\tCtrl+Y")
                    );
                    assert!(layout::root_leaf(root, file)?);
                    assert_eq!(
                        shell.selected(file, Some(&controls), Some(group))?,
                        Some(Choice::Application(Action::File(Redo)))
                    );
                    let children = level(group.menu, &shell.context, 0)?;
                    let layout = children.iter().find(|row| row.name.starts_with("撤销布局"));
                    assert_eq!(layout.is_some(), complete || !hidden);
                    if let Some(row) = layout {
                        let select = || shell.selected(row.id, Some(&controls), Some(group));
                        assert_eq!(
                            select()?,
                            Some(Choice::Application(Action::Layout(LayoutAction::Undo)))
                        );
                        unsafe { AppendMenuW(root, MF_STRING, row.id as _, w!("伪造")) }
                            .map_err(error)?;
                        assert!(select().is_err());
                    }
                    for id in [FIRST + 1, FIRST + 2] {
                        assert!(controls.resolve(&shell, id).is_err());
                        assert!(files::guard(&shell, id - FIRST, &policy).is_err());
                    }
                    assert_eq!(verbs.calls.get(), 0);
                }
                Ok(())
            })?;
        }
        Ok(())
    })
}

#[test]
#[ignore = "inert IContextMenu; owned non-input desktop; stop at selection"]
fn private_background_menus() -> AppResult<()> {
    shellcheck::private("menu-history", |fixture, out| {
        println!("menu_history_dir={}", out.display());
        let dir = Bound::item("mock".into(), None);
        let mut req = Request {
            owner: fixture.owner,
            at: fixture.at,
            items: &[],
            ..request(&dir)
        };
        let policy = history(&req)?;
        let scope = MenuScope::Desktop;
        let session = Session::new(false, false);
        let mut prefs = session.current();
        prefs.menu_organization = true;
        let roots =
            ["vendor.search-2", "undo"].map(|verb| visibility::standard(scope, verb, "").key);
        let folder = prefs.create_folder(scope, &roots, None, "常用")?;
        for key in &roots {
            prefs.move_node(scope, &roots, key, Some(&folder), None)?;
        }
        session.commit(prefs)?;
        for mode in Mode::ALL {
            req.mode = mode;
            let (shell, verbs) = background(&req, &policy)?;
            let list = session.in_menu(|| Catalog::new(&req, &shell, &policy))?;
            assert_eq!(list.rows[0].label, "常用");
            assert_eq!(list.rows[0].children.len(), 1);
            let manage = list.rows.last().unwrap();
            assert_eq!(manage.label, "桌面管理(&M)");
            for (shortcut, action) in [
                ("Ctrl+Z", LayoutAction::Undo),
                ("Ctrl+Y", LayoutAction::Redo),
            ] {
                let (parent, index) = Row::forwarded(&list.rows, shortcut).unwrap();
                assert_eq!(parent, list.rows.len() - 1);
                assert_eq!(
                    list.resolve(&shell, manage.children[index].command.unwrap())?,
                    Choice::Application(Action::Layout(action))
                );
            }
            let undo = manage
                .children
                .iter()
                .position(|r| r.accelerator == "Ctrl+Z")
                .unwrap();
            let path = [list.rows.len() - 1, undo];
            let png = out.join(mode.name());
            let load = |_| Err("不应加载扩展子菜单".into());
            let id = if crate::menu::presenter::Style::for_mode(mode).is_none() {
                probe::grouped::drive(req.owner, &path, &png, || {
                    mirror::show(req.owner, req.at, &list.rows, &load)
                })?
            } else {
                presenter::management::grouped(&req, &list.rows, &path, &png, &load)?
            };
            assert_eq!(
                list.resolve(&shell, id.unwrap())?,
                Choice::Application(Action::Layout(LayoutAction::Undo))
            );
            println!("{mode:?} grouped path={path:?} layout_undo=selected");
            assert_eq!(verbs.calls.get(), 0);
        }
        req.mode = Mode::Native;
        for complete in [false, true] {
            let (shell, verbs) = background(&req, &policy)?;
            // Search, separator, Desktop Management → Display, Refresh, Undo, Redo.
            let path = [2, 3];
            let png = out.join(if complete { "complete" } else { "classic" });
            let choice = probe::grouped::drive(req.owner, &path, &png, || {
                shell
                    .track_inner(&req, Some(&policy), &|| Ok(()), complete)
                    .map_err(String::from)
            })?;
            assert_eq!(
                choice,
                Some(Choice::Application(Action::Layout(LayoutAction::Redo)))
            );
            println!(
                "native complete={complete} layout_redo=selected extension_calls={}",
                verbs.calls.get()
            );
            assert_eq!(verbs.calls.get(), 0);
        }
        Ok(())
    })
}
