use super::*;
use windows::core::{HRESULT, HSTRING, PSTR, implement, w};

type Callback = Rc<Cell<Option<Box<dyn FnOnce()>>>>;

#[implement(IContextMenu)]
struct Provider(Rc<Cell<&'static str>>, Callback);

impl IContextMenu_Impl for Provider_Impl {
    fn QueryContextMenu(&self, _: HMENU, _: u32, _: u32, _: u32, _: u32) -> HRESULT {
        E_NOTIMPL
    }
    fn InvokeCommand(&self, _: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetCommandString(
        &self,
        _: usize,
        kind: u32,
        _: *const u32,
        text: PSTR,
        max: u32,
    ) -> windows::core::Result<()> {
        if let Some(callback) = self.1.take() {
            callback();
        }
        let word = HSTRING::from(self.0.get());
        if kind != GCS_VERBW || word.len() >= max as usize || word.is_empty() {
            return Err(E_NOTIMPL.into());
        }
        unsafe { std::ptr::copy_nonoverlapping(word.as_ptr(), text.0.cast(), word.len() + 1) };
        Ok(())
    }
}

#[test]
fn only_the_original_branch_can_enable_a_bound_leaf() -> AppResult<()> {
    for case in [
        "enabled",
        "unknown",
        "empty",
        "changed",
        "ancestor",
        "duplicate",
        "early",
        "failed",
        "nested",
        "data",
        "withdrawn",
        "late_data",
        "wrong_page",
        "still_grey",
        "grey_changed",
        "grey_data",
        "grey_duplicate",
        "grey_nested",
        "reopen_selected",
        "reopen_other",
        "reopen_ancestor",
        "reopen_ancestor_before_check",
        "reopen_sibling",
    ] {
        let popup = Popup(unsafe { CreatePopupMenu().map_err(error)? });
        let child = unsafe { CreatePopupMenu().map_err(error)? };
        let verb = Rc::new(Cell::new(match case {
            "unknown" => "",
            "empty" => "emptyrecyclebin",
            _ => "vendor.run",
        }));
        let callback = Callback::default();
        let native = Native {
            popup,
            context: Provider(verb.clone(), callback.clone()).into(),
            count: 1,
            flags: CMF_ITEMMENU,
            empty: None,
            layout: None,
            desktop: None,
            preview: None,
        };
        let root = native.popup.0;
        let row = |data| unsafe {
            SetMenuItemInfoW(
                child,
                FIRST,
                false,
                &MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as _,
                    fMask: MIIM_DATA | MIIM_STATE,
                    dwItemData: data,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let group = if case.starts_with("reopen_ancestor") || case == "reopen_sibling" {
            unsafe {
                let group = CreatePopupMenu().map_err(error)?;
                AppendMenuW(root, MF_POPUP, group.0 as _, w!("Outer")).map_err(error)?;
                group
            }
        } else {
            root
        };
        let sibling = if case == "reopen_sibling" {
            unsafe {
                let sibling = CreatePopupMenu().map_err(error)?;
                AppendMenuW(root, MF_POPUP, sibling.0 as _, w!("Sibling")).map_err(error)?;
                Some(sibling)
            }
        } else {
            None
        };
        unsafe {
            AppendMenuW(group, MF_POPUP, child.0 as _, w!("Group")).map_err(error)?;
            AppendMenuW(child, MF_GRAYED, FIRST as _, w!("Run")).map_err(error)?;
            if case == "ancestor" {
                let _ = EnableMenuItem(root, 0, MF_BYPOSITION | MF_GRAYED);
            }
            if case == "duplicate" {
                AppendMenuW(root, MF_STRING, FIRST as _, w!("Run")).map_err(error)?;
            }
        }
        let selection = Rc::new(Selection::new(&native, None)?);
        if group != root {
            selection.initialize(group, || Some(LRESULT(0)));
        }
        if case == "still_grey" || case.starts_with("grey_") {
            selection.initialize(child, || {
                match case {
                    "grey_changed" => verb.set("other"),
                    "grey_data" => unsafe {
                        row(1);
                        let _ = EnableMenuItem(child, FIRST, MF_GRAYED);
                    },
                    "grey_duplicate" => unsafe {
                        AppendMenuW(root, MF_STRING, FIRST as _, w!("Run")).unwrap();
                    },
                    "grey_nested" => {
                        selection.initialize(child, || None);
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            });
            selection.closing(child);
            selection.closed(child);
            verb.set("vendor.run");
            unsafe {
                if case == "grey_data" {
                    row(0);
                    let _ = EnableMenuItem(child, FIRST, MF_GRAYED);
                } else if case == "grey_duplicate" {
                    DeleteMenu(root, 1, MF_BYPOSITION).map_err(error)?;
                }
            }
        }
        if case == "early" {
            row(0);
        }
        let page = if case == "wrong_page" { root } else { child };
        selection.initialize(page, || {
            match case {
                "changed" => verb.set("other"),
                "withdrawn" => callback.set(Some(Box::new(move || unsafe {
                    DeleteMenu(child, FIRST, MF_BYCOMMAND).unwrap();
                }))),
                "nested" => {
                    selection.initialize(child, || None);
                }
                "ancestor" => unsafe {
                    let _ = EnableMenuItem(root, 0, MF_BYPOSITION);
                },
                "duplicate" => unsafe {
                    DeleteMenu(root, 1, MF_BYPOSITION).unwrap();
                },
                _ => {}
            }
            row(usize::from(case == "data"));
            (case != "failed").then_some(LRESULT(0))
        });
        if case == "withdrawn" {
            unsafe { AppendMenuW(child, MF_STRING, FIRST as _, w!("Run")).map_err(error)? };
        }
        if case == "late_data" {
            row(1);
        }
        verb.set("vendor.run");
        if case.starts_with("reopen_") {
            let other = Popup(unsafe { CreatePopupMenu().map_err(error)? });
            selection.projected(child, FIRST)?;
            selection.closing(child);
            selection.closed(child);
            if group != root {
                selection.closing(group);
                selection.closed(group);
            }
            let unrelated = sibling.unwrap_or(other.0);
            selection.closed(unrelated);
            if case == "reopen_ancestor_before_check" {
                selection.initialize(group, || Some(LRESULT(0)));
                assert!(selection.resolve(&native, FIRST).is_err());
                continue;
            }
            let reopened = match case {
                "reopen_selected" => child,
                "reopen_ancestor" => group,
                _ => unrelated,
            };
            let session = Rc::downgrade(&selection);
            callback.set(Some(Box::new(move || {
                session
                    .upgrade()
                    .unwrap()
                    .initialize(reopened, || Some(LRESULT(0)));
            })));
            selection.closing(root);
            assert!(callback.take().is_none());
            assert_eq!(
                selection.resolve(&native, FIRST).is_ok(),
                matches!(case, "reopen_other" | "reopen_sibling"),
                "{case}"
            );
        } else if matches!(case, "enabled" | "still_grey") {
            selection.projected(child, FIRST)?;
            let Pick::Shell(command) = selection.resolve(&native, FIRST)? else {
                panic!("expected a provider command")
            };
            assert_eq!(command.offset, 0);
            command.verify(&native)?;
        } else {
            assert!(selection.projected(child, FIRST).is_err(), "{case}");
        }
    }
    Ok(())
}
