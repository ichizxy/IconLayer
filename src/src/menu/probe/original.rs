//! Private STA: pass the production tracker a recording COM object.
//! Nothing from this driver is ever bound to Explorer or the clipboard.
use super::*;
use windows::core::{HRESULT, HSTRING, implement, w};

mod virtual_files;
use virtual_files::Offer;

type Shape = Vec<(u32, u32, u32, HMENU)>;

fn shape(menu: HMENU) -> windows::core::Result<Shape> {
    (0..unsafe { GetMenuItemCount(Some(menu)) })
        .map(|pos| {
            let mut row = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_STATE | MIIM_FTYPE | MIIM_SUBMENU,
                ..Default::default()
            };
            unsafe { GetMenuItemInfoW(menu, pos as u32, true, &mut row)? };
            Ok((row.wID, row.fState.0, row.fType.0, row.hSubMenu))
        })
        .collect()
}

#[derive(Default)]
struct Trace {
    root: Cell<HMENU>,
    child: Cell<HMENU>,
    queried: RefCell<Shape>,
    shown: Cell<bool>,
    opened: Cell<bool>,
    closed: Cell<bool>,
    calls: Cell<u32>,
    offset: Cell<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Paste {
    Fail,
    Allow,
    Disabled,
    EnableOnInit,
    Revoke,
}

#[implement(IContextMenu2)]
struct Fixture(Rc<Trace>, Offer, Paste);

impl IContextMenu_Impl for Fixture_Impl {
    fn QueryContextMenu(
        &self,
        menu: HMENU,
        pos: u32,
        first: u32,
        last: u32,
        flags: u32,
    ) -> HRESULT {
        if (pos, first, last, flags) != (0, FIRST, LAST, CMF_NORMAL | CMF_EXTENDEDVERBS)
            || !self.0.root.replace(menu).is_invalid()
        {
            return E_INVALIDARG;
        }
        let populate = || unsafe {
            let child = CreatePopupMenu()?;
            self.0.child.set(child);
            let enabled =
                self.1.offered()? && !matches!(self.2, Paste::Disabled | Paste::EnableOnInit);
            let state = if enabled { MF_STRING } else { MF_GRAYED };
            AppendMenuW(menu, state, 5, w!("粘贴"))?;
            AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            AppendMenuW(menu, MF_POPUP, child.0 as _, w!("发送到"))?;
            AppendMenuW(menu, MF_DISABLED, 1, w!("粘贴快捷方式"))?;
            self.0.queried.replace(shape(menu)?);
            windows::core::Result::Ok(())
        };
        populate().map_or_else(|e| e.code(), |_| HRESULT(8))
    }

    fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        self.0.calls.set(self.0.calls.get() + 1);
        if !info.is_null() {
            self.0.offset.set(unsafe { (*info).lpVerb.0 as usize });
        }
        if self.0.offset.get() == 4 && matches!(self.2, Paste::Allow | Paste::EnableOnInit) {
            return self.1.consume();
        }
        Err(E_NOTIMPL.into()) // a failed call must not be replayed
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
            4 => "paste",
            7 => "vendor.dynamic",
            _ => return Err(E_NOTIMPL.into()),
        });
        if kind != GCS_VERBW || word.len() >= max as usize {
            return Err(E_NOTIMPL.into());
        }
        unsafe { std::ptr::copy_nonoverlapping(word.as_ptr(), value.0.cast(), word.len() + 1) };
        Ok(())
    }
}

impl IContextMenu2_Impl for Fixture_Impl {
    fn HandleMenuMsg(&self, msg: u32, w: WPARAM, _: LPARAM) -> windows::core::Result<()> {
        let menu = HMENU(w.0 as _);
        let child = self.0.child.get();
        match msg {
            WM_INITMENUPOPUP if menu == self.0.root.get() => {
                self.0.shown.set(
                    shape(menu)? == *self.0.queried.borrow()
                        && unsafe { GetMenuItemCount(Some(child)) } == 0,
                );
                if self.2 == Paste::EnableOnInit {
                    let _ = unsafe { EnableMenuItem(menu, 5, MF_BYCOMMAND | MF_ENABLED) };
                }
            }
            WM_INITMENUPOPUP if menu == child => {
                self.0.opened.set(true);
                unsafe { AppendMenuW(child, MF_CHECKED, 8, w!("测试目标"))? };
            }
            WM_UNINITMENUPOPUP if menu == child => {
                unsafe { RemoveMenu(child, 8, MF_BYCOMMAND)? };
                self.0.closed.set(true);
            }
            WM_UNINITMENUPOPUP if menu == self.0.root.get() && self.2 == Paste::Revoke => {
                // The item was enabled at selection, but the provider withdrew
                // permission before TrackPopupMenuEx returned its ID.
                let _ = unsafe { EnableMenuItem(menu, 5, MF_BYCOMMAND | MF_GRAYED) };
            }
            _ => {}
        }
        Ok(())
    }
}

pub(crate) fn untouched(owner: HWND, dir: &Path) -> AppResult<()> {
    if !crate::session::isolated() || unsafe { GetFocus() } != owner {
        return Err("需要隔离的菜单检查窗口".into());
    }
    let root = Bound::directory(dir)?;
    let req = Request {
        owner,
        at: POINT { x: 58, y: 40 },
        items: &[],
        dir: &root,
        layer: false,
        mode: Mode::Native,
        keys: Mods {
            ctrl: false,
            shift: true,
        },
    };
    let ops = crate::operations::Operations::new(owner, false)?;
    let arrangement = Arrangement::default();
    if ops.available(crate::operations::Command::Paste, &[], &root) {
        return Err("隔离应用不应有可粘贴的本地文件".into());
    }
    for (case, path, expected, stale, paste) in [
        ("cancel", &[][..], None, false, Paste::Allow),
        ("paste", &[0][..], Some(4), false, Paste::Fail),
        ("dynamic", &[2, 0][..], Some(7), false, Paste::Allow),
        ("stale", &[0][..], None, true, Paste::Allow),
        ("virtual", &[0][..], Some(4), false, Paste::Allow),
        (
            "enabled_on_init",
            &[0][..],
            Some(4),
            false,
            Paste::EnableOnInit,
        ),
        ("disabled", &[][..], None, false, Paste::Disabled),
        ("revoked", &[0][..], None, false, Paste::Revoke),
    ] {
        let trace = Rc::new(Trace::default());
        let offer = Offer::new().map_err(error)?;
        let context: IContextMenu2 = Fixture(trace.clone(), offer.clone(), paste).into();
        let native = Native::query(&req, context.cast().map_err(error)?)?;
        let initially_enabled = !matches!(paste, Paste::Disabled | Paste::EnableOnInit);
        if layout::root_leaf(native.popup.0, 1).is_ok()
            || native.offset(9).is_ok()
            || layout::root_leaf(native.popup.0, 5).unwrap_or(false) != initially_enabled
        {
            return Err("未拒绝禁用或越界的原生命令".into());
        }
        let mut report = Report::default();
        let validate = || {
            if stale && trace.shown.get() {
                return Err("检查目标已失效".into());
            }
            root.validate()
        };
        let result = grouped::drive(owner, path, &dir.join(format!("original-{case}")), || {
            req.run_original(
                native,
                crate::menu::original::CommandHost {
                    dialog_owner: owner,
                    operations: &ops,
                    arrangement: &arrangement,
                },
                &validate,
                |_, _| Err("拒绝调用应用命令".into()),
                &mut report,
            )
            .map_err(String::from)
        });
        let dynamic = expected == Some(7);
        let consumed = expected == Some(4) && matches!(paste, Paste::Allow | Paste::EnableOnInit);
        offer.check(case, consumed)?;
        if !trace.shown.get()
            || trace.opened.get() != dynamic
            || trace.closed.get() != dynamic
            || trace.calls.get() != u32::from(expected.is_some())
            || trace.offset.get() != expected.unwrap_or(0)
            || result.is_err() != (stale || dynamic || matches!(paste, Paste::Fail | Paste::Revoke))
            || consumed && (report.dispatch_owner != "shell" || report.cancelled)
            || paste == Paste::Revoke && report.stage != "selection"
            || report.count as u32 != trace.calls.get()
            || ROUTE.with_borrow(Option::is_some)
            || unsafe { GetFocus() } != owner
        {
            return Err(format!(
                "原始菜单检查失败 {case}: shown={} opened={} closed={} calls={} offset={} result={result:?}",
                trace.shown.get(),
                trace.opened.get(),
                trace.closed.get(),
                trace.calls.get(),
                trace.offset.get()
            ));
        }
        println!(
            r#"{{"original_probe":"{case}","shape_unchanged":true,"fixture_calls":{},"virtual_consumed":{consumed},"prefetch":0,"commands":0}}"#,
            trace.calls.get()
        );
    }
    Ok(())
}

#[test]
fn virtual_paste_respects_the_provider_without_prefetch() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = crate::fixture::fresh_dir("virtual-paste")?;
        let window = crate::window::Window::new(
            vec![crate::Item {
                name: crate::fixture::MISSING_NAME.into(),
                source: dir.join(crate::fixture::MISSING_NAME).into(),
            }],
            false,
        )?;
        unsafe {
            let _ = ShowWindow(window.hwnd, SW_SHOWNORMAL);
            if !IsWindowVisible(window.hwnd).as_bool() {
                let _ = ShowWindow(window.hwnd, SW_SHOWNORMAL);
            }
            let _ = SetFocus(Some(window.hwnd));
        }
        untouched(window.hwnd, &dir)
    })
}

#[test]
fn dynamic_offsets_belong_to_the_successful_init_that_added_them() -> AppResult<()> {
    use crate::menu::original::{Pick, Selection};
    crate::check::menus::private(|| unsafe {
        for (case, id, allowed) in [
            ("preexisting", 5, false),
            ("provider", 8, true),
            ("failure", 8, false),
            ("nested_failure", 8, false),
            ("nested_success", 8, true),
            ("nested_preexisting", 5, false),
        ] {
            let trace = Rc::new(Trace::default());
            let context: IContextMenu2 =
                Fixture(trace.clone(), Offer::new().map_err(error)?, Paste::Allow).into();
            let popup = Popup(CreatePopupMenu().map_err(error)?);
            let child = CreatePopupMenu().map_err(error)?;
            AppendMenuW(popup.0, MF_POPUP, child.0 as _, w!("发送到")).map_err(error)?;
            trace.root.set(popup.0);
            trace.child.set(child);
            let native = Native {
                popup,
                context: context.cast().map_err(error)?,
                count: 8,
                flags: CMF_ITEMMENU,
                empty: None,
                layout: None,
                desktop: None,
                preview: None,
            };
            let selection = Selection::new(&native, None)?;
            let provider = Provider::new(&native.context);
            // Offset 4 is a valid paste verb but was not supplied at query
            // time. The real provider callback adds only offset 7.
            AppendMenuW(child, MF_STRING, 5, w!("粘贴")).map_err(error)?;
            let initialize = || {
                provider
                    .message(WM_INITMENUPOPUP, WPARAM(child.0 as _), LPARAM(0))
                    .filter(|_| !matches!(case, "failure" | "nested_failure"))
            };
            if case.starts_with("nested_") {
                selection.initialize(child, || {
                    selection.initialize(child, initialize);
                    (case == "nested_failure").then_some(LRESULT(0))
                });
            } else {
                selection.initialize(child, initialize);
            }
            assert!(trace.opened.get());
            selection.selected(WPARAM(id as _), LPARAM(child.0 as _));
            selection.closing(child);
            let picked = selection.resolve(&native, id);
            if allowed {
                let Pick::Shell(command) = picked? else {
                    panic!("expected provider command")
                };
                assert_eq!(command.offset, 7);
                assert_eq!(command.verb.as_deref(), Some("vendor.dynamic"));
                command.verify(&native)?;
            } else {
                assert!(picked.is_err(), "{case}");
            }
            assert_eq!(trace.calls.get(), 0);
        }
        Ok(())
    })
}

#[test]
fn projected_file_command_keeps_shell_identity() -> AppResult<()> {
    use crate::menu::original::{Pick, Selection};
    crate::check::menus::private(|| unsafe {
        let context: IContextMenu2 =
            Fixture(Rc::default(), Offer::new().map_err(error)?, Paste::Allow).into();
        let popup = Popup(CreatePopupMenu().map_err(error)?);
        let mirror = Popup(CreatePopupMenu().map_err(error)?);
        let child = CreatePopupMenu().map_err(error)?;
        AppendMenuW(popup.0, MF_POPUP, child.0 as _, w!("发送到")).map_err(error)?;
        AppendMenuW(popup.0, MF_STRING, 8, w!("原始命令")).map_err(error)?;
        AppendMenuW(mirror.0, MF_OWNERDRAW, 8, None).map_err(error)?;
        let native = Native {
            popup,
            context: context.cast().map_err(error)?,
            count: 8,
            flags: CMF_ITEMMENU,
            empty: None,
            layout: None,
            desktop: None,
            preview: None,
        };
        let select = |parent: HMENU| {
            let s = Selection::new(&native, None).unwrap();
            s.selected(WPARAM(8), LPARAM(parent.0 as _));
            s
        };
        let finish = |s: Selection, parent: HMENU| {
            s.closing(parent);
            s.selected(WPARAM(0xffff0000), LPARAM(0));
            s.resolve(&native, 8)
        };
        let Pick::Shell(picked) = finish(select(mirror.0), mirror.0)? else {
            panic!("provider command")
        };
        assert_eq!(picked.verb.as_deref(), Some("vendor.dynamic"));
        picked.verify(&native)?;
        assert!(finish(select(child), child).is_err());
        let s = select(mirror.0);
        let _ = EnableMenuItem(mirror.0, 8, MF_BYCOMMAND | MF_GRAYED);
        assert!(finish(s, mirror.0).is_err());
        let _ = EnableMenuItem(mirror.0, 8, MF_BYCOMMAND | MF_ENABLED);
        let revoked = select(mirror.0);
        revoked.closing(mirror.0);
        let _ = EnableMenuItem(mirror.0, 8, MF_BYCOMMAND | MF_GRAYED);
        revoked.closed(mirror.0);
        let _ = EnableMenuItem(mirror.0, 8, MF_BYCOMMAND | MF_ENABLED);
        assert!(revoked.resolve(&native, 8).is_err());
        let root = native.popup.0;
        // Both the source and the mirror can report withdrawal. A later
        // re-enable must not erase the failure observed on either one.
        for (from, disabled, flags, allow) in [
            (root, Some(root), MF_GRAYED, false),
            (root, None, MF_DISABLED, false),
            (root, Some(mirror.0), MF_HILITE, false),
            (mirror.0, Some(root), MF_HILITE, false),
            (root, None, MF_POPUP | MF_GRAYED, true),
            (mirror.0, None, MF_SEPARATOR | MF_GRAYED, true),
        ] {
            let s = select(mirror.0);
            for menu in [mirror.0, root] {
                s.closing(menu);
                s.closed(menu);
            }
            if let Some(menu) = disabled {
                let _ = EnableMenuItem(menu, 8, MF_BYCOMMAND | MF_GRAYED);
            }
            s.selected(WPARAM(((flags.0 << 16) | 8) as _), LPARAM(from.0 as _));
            if let Some(menu) = disabled {
                let _ = EnableMenuItem(menu, 8, MF_BYCOMMAND | MF_ENABLED);
            }
            assert_eq!(s.resolve(&native, 8).is_ok(), allow, "{flags:?}");
        }
        let s = select(mirror.0);
        let moved = Selection::new(&native, None)?;
        let moved_mirror = Selection::new(&native, None)?;
        RemoveMenu(native.popup.0, 8, MF_BYCOMMAND).map_err(error)?;
        AppendMenuW(child, MF_STRING, 8, w!("替换命令")).map_err(error)?;
        assert!(finish(s, mirror.0).is_err());
        assert!(picked.verify(&native).is_err());
        // The visible mirror has closed. A provider callback on the new
        // parent can still revoke its row, even without a selection message.
        moved_mirror.selected(WPARAM(8), LPARAM(mirror.0.0 as _));
        moved_mirror.closing(mirror.0);
        moved_mirror.closed(mirror.0);
        moved_mirror.closing(child);
        let _ = EnableMenuItem(child, 8, MF_BYCOMMAND | MF_GRAYED);
        moved_mirror.closed(child);
        let _ = EnableMenuItem(child, 8, MF_BYCOMMAND | MF_ENABLED);
        assert!(moved_mirror.resolve(&native, 8).is_err());
        // Reparenting before the highlight is presentation. Reparenting
        // after it (above) is not the command the user picked.
        moved.selected(WPARAM(8), LPARAM(child.0 as _));
        moved.closing(child);
        let Pick::Shell(command) = moved.resolve(&native, 8)? else {
            panic!("provider command")
        };
        assert_eq!(command.offset, 7);
        assert_eq!(command.verb.as_deref(), Some("vendor.dynamic"));
        assert!(moved.resolve(&native, 8).is_err());
        AppendMenuW(native.popup.0, MF_STRING, 8, w!("重复命令")).map_err(error)?;
        assert!(finish(select(mirror.0), mirror.0).is_err());
        let ambiguous = Selection::new(&native, None)?;
        RemoveMenu(child, 8, MF_BYCOMMAND).map_err(error)?;
        assert!(ambiguous.resolve(&native, 8).is_err());
        let unknown = Selection::new(&native, None)?;
        AppendMenuW(native.popup.0, MF_STRING, 5, w!("粘贴")).map_err(error)?;
        unknown.selected(WPARAM(5), LPARAM(native.popup.0.0 as _));
        assert!(unknown.resolve(&native, 5).is_err());
        Ok(())
    })
}
