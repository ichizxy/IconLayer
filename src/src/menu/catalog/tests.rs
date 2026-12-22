//! Shared recording stub. The effects matrix uses its own unregistered
//! provider, which writes only to exclusive fixture directories.
use super::*;
mod background;
mod collected;
mod effects;
mod grouped;
mod integrity;
mod invocation;
mod matrix;
mod organized;
mod shelf;
mod shell_rename;
pub(in crate::menu) mod shellcheck;
use crate::{operations::Operations, settings::Session};
use std::cell::Cell;
use windows::core::{HRESULT, HSTRING, implement, w};

#[derive(Clone, Copy, Debug)]
pub(in crate::menu) enum Mutation {
    Append,
    Replace,
    Reenter(HWND),
}

#[derive(Default)]
pub(in crate::menu) struct Counts {
    pub(in crate::menu) events: RefCell<Vec<(u32, HMENU)>>,
    pub(in crate::menu) positions: RefCell<Vec<isize>>,
    pub(in crate::menu) measured: Cell<u32>,
    pub(in crate::menu) drawn: Cell<u32>,
    pub(in crate::menu) transient: Cell<Option<Mutation>>,
    root: Cell<u32>,
    branch: Cell<u32>,
    closed: Cell<u32>,
    pub(in crate::menu) calls: Cell<u32>,
    last: RefCell<Option<invocation::Call>>,
    changed: Cell<bool>,
    pub(in crate::menu) accept: Cell<bool>,
}

#[implement(IContextMenu2)]
struct ProviderFixture(HMENU, Rc<Counts>);

impl IContextMenu_Impl for ProviderFixture_Impl {
    fn QueryContextMenu(&self, _: HMENU, _: u32, _: u32, _: u32, _: u32) -> HRESULT {
        E_NOTIMPL
    }
    fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        self.1.calls.set(self.1.calls.get() + 1);
        self.1
            .last
            .replace(unsafe { invocation::Call::capture(info) });
        if self.1.accept.get() {
            return Ok(());
        }
        Err(E_NOTIMPL.into())
    }
    fn GetCommandString(
        &self,
        offset: usize,
        kind: u32,
        _: *const u32,
        value: PSTR,
        max: u32,
    ) -> windows::core::Result<()> {
        let word = HSTRING::from(match offset {
            1 if self.1.changed.get() => "delete",
            1 => "vendor.search",
            2 | 5 => "archive.unpack",
            3 => "empty",
            8 | 9 => "copy",
            10 => "undo",
            invocation::PROPERTIES => "properties",
            12 => "archive.tools",
            13 | 14 => "archive.more",
            _ => return Err(E_NOTIMPL.into()),
        });
        if kind != GCS_VERBW || word.len() >= max as usize {
            return Err(E_NOTIMPL.into());
        }
        unsafe { std::ptr::copy_nonoverlapping(word.as_ptr(), value.0.cast(), word.len() + 1) };
        Ok(())
    }
}

impl ProviderFixture_Impl {
    fn set_leaf_id(&self, id: u32) -> windows::core::Result<()> {
        unsafe {
            SetMenuItemInfoW(
                self.0,
                0,
                true,
                &MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as _,
                    fMask: MIIM_ID,
                    wID: id,
                    ..Default::default()
                },
            )
        }
    }
}

impl IContextMenu2_Impl for ProviderFixture_Impl {
    fn HandleMenuMsg(&self, msg: u32, w: WPARAM, l: LPARAM) -> windows::core::Result<()> {
        let counts = &self.1;
        if matches!(msg, WM_INITMENUPOPUP | WM_UNINITMENUPOPUP) {
            counts.events.borrow_mut().push((msg, HMENU(w.0 as _)));
        }
        match msg {
            WM_INITMENUPOPUP if w.0 == self.0.0 as usize => {
                counts.positions.borrow_mut().push(l.0);
                match counts.transient.get() {
                    Some(Mutation::Append) => unsafe {
                        AppendMenuW(self.0, MF_STRING, 5, w!("Temporary"))?;
                    },
                    Some(Mutation::Replace) => self.set_leaf_id(5)?,
                    Some(Mutation::Reenter(owner)) => unsafe {
                        SendMessageW(owner, WM_INITMENUPOPUP, Some(w), Some(l));
                    },
                    None => {}
                }
                counts.branch.set(counts.branch.get() + 1);
                if unsafe { GetMenuItemCount(Some(self.0)) } == 0 {
                    unsafe {
                        AppendMenuW(self.0, MF_CHECKED, 3, w!("解压到此处"))?;
                        AppendMenuW(self.0, MF_DISABLED, 5, w!("不可用"))?;
                    }
                }
            }
            WM_INITMENUPOPUP => counts.root.set(counts.root.get() + 1),
            WM_UNINITMENUPOPUP => {
                if w.0 == self.0.0 as usize {
                    match counts.transient.get() {
                        Some(Mutation::Append) => unsafe {
                            DeleteMenu(self.0, 1, MF_BYPOSITION)?;
                        },
                        Some(Mutation::Replace) => self.set_leaf_id(3)?,
                        _ => {}
                    }
                }
                counts.closed.set(counts.closed.get() + 1);
            }
            WM_MEASUREITEM if w.0 == 0 && l.0 != 0 => {
                counts.measured.set(counts.measured.get() + 1);
            }
            WM_DRAWITEM if w.0 == 0 && l.0 != 0 => {
                counts.drawn.set(counts.drawn.get() + 1);
            }
            _ => {}
        }
        Ok(())
    }
}

pub(in crate::menu) fn menu() -> AppResult<(Native, Rc<Counts>)> {
    let counters = Rc::new(Counts::default());
    let popup = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
    let child = unsafe { CreatePopupMenu() }.map_err(error)?;
    unsafe {
        AppendMenuW(popup.0, MF_SEPARATOR, 0, None).map_err(error)?;
        AppendMenuW(popup.0, MF_POPUP, child.0 as _, w!("7-Zip")).map_err(error)?;
        AppendMenuW(popup.0, MF_STRING, 1, w!("数字扩展")).map_err(error)?;
        AppendMenuW(popup.0, MF_STRING, 2, w!("搜索 Everything…")).map_err(error)?;
        AppendMenuW(popup.0, MF_STRING, 4, w!("不受信的清空命令")).map_err(error)?;
        AppendMenuW(popup.0, MF_SEPARATOR, 0, None).map_err(error)?;
    }
    let context: IContextMenu2 = ProviderFixture(child, counters.clone()).into();
    Ok((
        Native {
            popup,
            context: context.cast().map_err(error)?,
            empty: None,
            layout: None,
            desktop: None,
            preview: None,
            count: 5,
            flags: CMF_ITEMMENU,
        },
        counters,
    ))
}

// Deterministic canonical IDs for branches that are eligible for rules.
// Other mock menus intentionally keep their anonymous submenus.
fn branch_verb(menu: HMENU, position: u32, id: u32) -> AppResult<()> {
    let info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_ID,
        wID: id,
        ..Default::default()
    };
    unsafe { SetMenuItemInfoW(menu, position, true, &info) }.map_err(error)
}

pub(in crate::menu) fn request(item: &Bound) -> Request<'_> {
    Request {
        owner: HWND::default(),
        items: std::slice::from_ref(item),
        dir: item,
        layer: true,
        at: POINT::default(),
        keys: Mods::default(),
        mode: Mode::Builtin,
    }
}

fn policy(req: &Request<'_>) -> AppResult<files::Policy> {
    let ops = Operations::new(req.owner, false)?;
    Ok(files::Policy::new(req, &ops, Arrangement::default()))
}

#[test]
fn custom_icon_is_a_single_selection_management_command_in_every_style() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into(), None);
        let pair = [item.clone(), item.clone()];
        let expected = Choice::Application(Action::CustomizeIcon);
        let mut req = request(&item);
        let policy = policy(&req)?;
        for (layer, count) in [(true, 1), (true, 2), (true, 0), (false, 1)] {
            req.layer = layer;
            req.items = &pair[..count];
            let available = layer && count == 1;
            for mode in Mode::ALL {
                req.mode = mode;
                let (native, calls) = menu()?;
                let list = Catalog::new(&req, &native, &policy)?;
                let parent = list.rows.last().unwrap();
                assert_eq!(parent.label, "桌面管理(&M)");
                assert!(!list.rows.iter().any(|r| r.label.starts_with("更改图标")));
                let icon = parent
                    .children
                    .iter()
                    .find(|r| r.label.starts_with("更改图标"));
                assert_eq!(icon.is_some(), available);
                if let Some(child) = icon {
                    assert_eq!(list.resolve(&native, child.command.unwrap())?, expected);
                }
                drop(list);
                let group = manager::Group::attach(&native, &req, Some(&policy), false)?;
                let id = unsafe { GetMenuItemID(group.menu, 0) };
                if available {
                    assert_eq!(native.selected(id, None, Some(group))?, Some(expected));
                } else {
                    assert!(group.resolve(native.popup.0, 0x8502)?.is_none());
                }
                assert_eq!(calls.calls.get(), 0);
            }
        }
        Ok(())
    })
}

#[test]
fn current_numeric_extension_and_lazy_child_are_checked_on_selection() -> AppResult<()> {
    let item = Bound::item("test".into(), None);
    let req = request(&item);
    let policy = policy(&req)?;
    let (shell, counts) = menu()?;
    let mut list = Catalog::new(&req, &shell, &policy)?;
    assert_eq!((counts.root.get(), counts.branch.get()), (1, 0));
    assert_eq!(list.rows[0].label, "7-Zip");
    assert_eq!(list.rows[1].label, "数字扩展");
    assert_eq!(list.rows[2].label, "搜索 Everything…");
    assert!(!list.rows.iter().any(|r| r.label.contains("清空")));
    let numeric = list.rows[1].command.unwrap();
    let search = list.rows[2].command.unwrap();
    assert_eq!(
        list.resolve(&shell, numeric)?,
        Choice::Native {
            offset: 0,
            verb: "extension"
        }
    );
    assert_eq!(
        list.resolve(&shell, search)?,
        Choice::Native {
            offset: 1,
            verb: "extension"
        }
    );
    let rows = list.load(list.rows[0].lazy.unwrap(), &req, &shell, &policy)?;
    assert_eq!(counts.branch.get(), 1);
    assert!(rows[0].checked && !rows[1].enabled);
    assert!(list.resolve(&shell, rows[1].command.unwrap()).is_err());
    let sub = rows[0].command.unwrap();
    assert_eq!(
        list.resolve(&shell, sub)?,
        Choice::Native {
            offset: 2,
            verb: "extension"
        }
    );
    assert!(list.resolve(&shell, usize::MAX).is_err());
    counts.changed.set(true);
    assert!(list.resolve(&shell, search).is_err());
    unsafe {
        AppendMenuW(shell.popup.0, MF_STRING, 3, w!("重复")).map_err(error)?;
        ModifyMenuW(shell.popup.0, 1, MF_BYCOMMAND | MF_STRING, 1, w!("已替换")).map_err(error)?;
    }
    assert!(list.resolve(&shell, sub).is_err());
    assert!(list.resolve(&shell, numeric).is_err());
    drop(list);
    assert_eq!((counts.closed.get(), counts.calls.get()), (2, 0));
    Ok(())
}

#[test]
fn root_and_child_visibility_match_across_styles_and_native() -> AppResult<()> {
    let item = Bound::item("test".into(), None);
    let mut req = request(&item);
    let session = Session::new(false, false);
    let policy = policy(&req)?;
    let (shell, counts) = menu()?;
    let mut prefs = session.current();
    prefs.menu_organization = true;
    let scope = visibility::scope(req.items);
    let mut shell = shell;
    shell.count = 13;
    branch_verb(shell.popup.0, 1, 13)?;
    let root = entries(&shell)?;
    let descriptions = visibility::identify(scope, &visibility::Path::default(), &root);
    let parent = visibility::Path::default().child(descriptions[1].as_ref().unwrap());
    let child = visibility::identify(
        scope,
        &parent,
        &[Entry {
            name: "解压到此处".into(),
            raw: Some("archive.unpack".into()),
            ..Default::default()
        }],
    );
    for row in [&descriptions[3], &child[0]] {
        let entry = row.as_ref().unwrap();
        prefs.hidden.insert((entry.scope, entry.key.clone()));
    }
    session.commit(prefs)?;
    session.in_menu(|| -> AppResult<()> {
        for mode in [Mode::Builtin, Mode::Custom] {
            req.mode = mode;
            let mut list = Catalog::new(&req, &shell, &policy)?;
            assert!(!list.rows.iter().any(|r| r.label.contains("Everything")));
            assert!(list.rows.first().is_some_and(|r| !r.label.is_empty()));
            assert!(
                !list
                    .rows
                    .windows(2)
                    .any(|p| p.iter().all(|r| r.label.is_empty()))
            );
            let manage = list.rows.last().unwrap();
            assert_eq!(manage.label, "桌面管理(&M)");
            assert!(manage.children.iter().any(|r| r.label.starts_with("设置")));
            assert!(
                manage
                    .children
                    .iter()
                    .any(|r| r.label.starts_with("完整原生"))
            );
            let rows = list.load(list.rows[0].lazy.unwrap(), &req, &shell, &policy)?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].label, "不可用");
        }
        req.mode = Mode::Native;
        let controls = files::Session::attach(&shell, &policy, false)?;
        let group = manager::Group::attach(&shell, &req, Some(&policy), false)?;
        let mut filter = Filter::new(&req, &shell, group.menu, &controls, &policy);
        filter.init(shell.popup.0)?;
        let native = entries(&shell)?;
        assert!(!native.iter().any(|entry| entry.id == 2));
        assert_eq!(native.last().unwrap().child, group.menu);
        filter.init(native[0].child)?;
        assert_eq!(unsafe { GetMenuItemCount(Some(native[0].child)) }, 1);
        assert!(!filter.allowed(2) && !filter.allowed(3));
        let (complete, _) = menu()?;
        let _ = manager::Group::attach(&complete, &req, Some(&policy), true)?;
        assert!(entries(&complete)?.iter().any(|entry| entry.id == 2));
        assert_eq!(counts.calls.get(), 0);
        Ok(())
    })
}

#[test]
fn untouched_native_popup_on_private_desktop() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = crate::fixture::fresh_dir("original-popup")?;
        shellcheck::with_owner("OriginalPopup", |owner| probe::untouched(owner, &dir))
    })
}

#[test]
fn organization_switch_covers_every_scope_without_elevating_previews() -> AppResult<()> {
    use crate::settings::{self, MenuScope};
    crate::check::menus::private(|| {
        let dir = Bound::directory(&crate::fixture::fresh_dir("menu-routing")?)?;
        let file = create::in_directory(create::Kind::Text("txt"), &dir)?;
        let multiple = [file.clone(), dir.clone()];
        let bin = Bound::item(format!("::{{{CLSID_RecycleBin:?}}}").into(), None);
        let other = Bound::item("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into(), None);
        let groups = [
            &[][..],
            std::slice::from_ref(&file),
            std::slice::from_ref(&dir),
            &multiple,
            std::slice::from_ref(&bin),
            std::slice::from_ref(&other),
        ];
        let session = Session::new(false, false);
        let mut prefs = session.current();
        let key = |scope| visibility::standard(scope, "copy", "复制").key;
        for scope in MenuScope::ALL {
            prefs.hidden.insert((scope, key(scope)));
        }
        for organize in [true, false] {
            prefs.menu_organization = organize;
            session.commit(prefs.clone())?;
            session.in_menu(|| -> AppResult<()> {
                let enabled = settings::menu_organization_enabled();
                assert_eq!(enabled, organize);
                for (scope, items) in MenuScope::ALL.into_iter().zip(groups) {
                    assert_eq!(visibility::scope(items), scope);
                    settings::menu_scope(scope);
                    assert_eq!(settings::hidden(scope, &key(scope)), organize);
                    assert_eq!(settings::has_menu_rules(scope), organize);
                    for mode in Mode::ALL {
                        let mut req = Request {
                            mode,
                            items,
                            ..request(&dir)
                        };
                        assert_eq!(
                            req.use_original(true, false, enabled, false)?,
                            mode == Mode::Native && !organize
                        );
                        assert!(req.use_original(true, false, enabled, true)?);
                        for explicit in [true, false] {
                            assert!(req.use_original(false, false, enabled, explicit).is_err());
                            assert!(req.use_original(true, true, enabled, explicit).is_err());
                        }
                        req.layer = false;
                        assert!(!req.use_original(true, false, enabled, true)?);
                    }
                }
                Ok(())
            })?;
        }
        assert_eq!(session.current().hidden, prefs.hidden);
        Ok(())
    })
}

#[test]
fn session_projection_preserves_shell_commands_and_retires_collapsed_tokens() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("test".into(), None);
        let session = Session::new(false, false);
        let mut prefs = session.current();
        prefs.menu_organization = true;
        prefs.hidden.insert((
            crate::settings::MenuScope::Folder,
            visibility::standard(crate::settings::MenuScope::Folder, "copy", "复制").key,
        ));
        session.commit(prefs)?;
        session.in_menu(|| -> AppResult<()> {
            for mode in Mode::ALL {
                let req = Request {
                    mode,
                    ..request(&item)
                };
                let scope = visibility::scope(req.items);
                assert!(!crate::settings::has_menu_rules(scope));
                assert_eq!(
                    req.use_original(true, false, crate::settings::has_menu_rules(scope), false)?,
                    mode == Mode::Native
                );
                let policy = files::Policy::shell(Arrangement::default());
                let (mut shell, counts) = menu()?;
                shell.count = 11;
                unsafe {
                    AppendMenuW(shell.popup.0, MF_STRING, 9, w!("复制")).map_err(error)?;
                    AppendMenuW(shell.popup.0, MF_DISABLED, 11, w!("撤销")).map_err(error)?;
                }
                let mut catalog = Catalog::session(&req, &shell, &policy)?;
                assert_eq!(counts.root.get(), 1);
                assert_eq!(counts.branch.get(), 0);
                assert!(
                    !catalog
                        .choices
                        .iter()
                        .any(|c| matches!(c, Choice::Application(Action::File(_))))
                );
                let command = |verb| {
                    catalog
                        .choices
                        .iter()
                        .position(|c| c.tag() == verb)
                        .unwrap()
                };
                let copy = command("copy");
                let undo = command("undo");
                assert!(matches!(
                    catalog.resolve(&shell, copy)?,
                    Choice::Native { offset: 8, .. }
                ));
                assert!(catalog.resolve(&shell, undo).is_err());
                unsafe {
                    RemoveMenu(shell.popup.0, 9, MF_BYCOMMAND).map_err(error)?;
                    AppendMenuW(shell.popup.0, MF_STRING, 9, w!("改名")).map_err(error)?;
                }
                assert!(matches!(
                    catalog.resolve(&shell, copy)?,
                    Choice::Native { offset: 8, .. }
                ));
                let index = catalog.rows.iter().find_map(|row| row.lazy).unwrap();
                let old = catalog.load(index, &req, &shell, &policy)?[0]
                    .command
                    .unwrap();
                catalog.close(index)?;
                assert_eq!(counts.closed.get(), 1);
                let new = catalog.load(index, &req, &shell, &policy)?[0]
                    .command
                    .unwrap();
                assert_ne!(old, new);
                assert!(catalog.resolve(&shell, old).is_err());
                assert_eq!(counts.branch.get(), 2);
                let original::Pick::Shell(selected) = catalog.finish(&shell, new)? else {
                    panic!()
                };
                assert_eq!(selected.offset, 2);
                assert_eq!(counts.closed.get(), 3);
                let mut report = Report::default();
                let operations = Operations::new(req.owner, false)?;
                assert!(
                    req.finish_session(
                        shell,
                        Some(original::Pick::Shell(selected)),
                        crate::menu::original::CommandHost {
                            dialog_owner: HWND_MESSAGE,
                            operations: &operations,
                            arrangement: &policy.view
                        },
                        &|| Ok(()),
                        |_, _| panic!("unexpected app fallback"),
                        &mut report,
                    )
                    .is_err()
                );
                assert_eq!(counts.calls.get(), 1);
                assert_eq!(report.count, 1);
                assert_eq!(report.dispatch_owner, "shell");
            }
            Ok(())
        })
    })
}
