//! A single inert provider, exercising the same popup handles multiple times.
//! Only inspect the resulting choices; never dispatch one.
use super::*;

fn siblings(child: HMENU, ids: [usize; 4]) -> AppResult<()> {
    unsafe {
        while GetMenuItemCount(Some(child)) > 0 {
            RemoveMenu(child, 0, MF_BYPOSITION).map_err(error)?;
        }
        for (id, label) in ids
            .into_iter()
            .zip([w!("解压一"), w!("解压二"), w!("同名"), w!("同名")])
        {
            AppendMenuW(child, MF_STRING, id, label).map_err(error)?;
        }
    }
    Ok(())
}

#[test]
fn revisiting_filtered_siblings_and_rebuilding_with_reused_ids() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("test".into(), None);
        let req = request(&item);
        let policy = policy(&req)?;
        let session = Session::new(false, false);
        let (mut shell, counts) = menu()?;
        shell.count = 8;
        let root = shell.popup.0;
        let child = unsafe { GetSubMenu(root, 1) };
        siblings(child, [3, 6, 5, 7])?;
        let scope = visibility::scope(req.items);
        let path = visibility::Path::default();
        let top = visibility::identify(scope, &path, &entries(&shell)?);
        let subpath = path.child(top[1].as_ref().unwrap());
        let sub =
            visibility::identify(scope, &subpath, &level(child, &shell.context, shell.count)?);
        let mut prefs = session.current();
        prefs.menu_organization = true;
        for entry in [&top[3], &sub[0], &sub[2]] {
            prefs
                .hidden
                .insert((scope, entry.as_ref().unwrap().key.clone()));
        }
        session.commit(prefs)?;
        let controls = files::Session::attach(&shell, &policy, false)?;
        let group = manager::Group::attach(&shell, &req, Some(&policy), false)?;
        let mut filter = Filter::new(&req, &shell, group.menu, &controls, &policy);
        let provider = Provider::new(&shell.context);
        let ids = || -> AppResult<_> { layout::ids(child) };
        session.in_menu(|| -> AppResult<()> {
            filter.init(root)?;
            for pass in 0..3 {
                provider.message(WM_INITMENUPOPUP, WPARAM(child.0 as _), LPARAM(0));
                filter.init(child)?;
                assert_eq!(ids()?, if pass == 2 { vec![6, 7, 8] } else { vec![6, 7] });
                assert!(filter.allowed(6) && filter.allowed(7));
                assert!(!filter.allowed(2) && !filter.allowed(3) && !filter.allowed(5));
                provider.message(WM_UNINITMENUPOPUP, WPARAM(child.0 as _), LPARAM(0));
                if pass == 1 {
                    unsafe { AppendMenuW(child, MF_STRING, 8, w!("新命令")) }.map_err(error)?;
                    filter.init(root)?;
                }
            }
            // Same handle, freshly built rows. IDs 3 and 5 are now the
            // visible second siblings, not the hidden first siblings.
            siblings(child, [6, 3, 7, 5])?;
            filter.init(child)?;
            filter.init(child)?;
            assert_eq!(ids()?, [3, 5]);
            assert!(!filter.allowed(6) && !filter.allowed(7) && !filter.allowed(2));
            for id in [3, 5] {
                assert!(filter.allowed(id));
                assert!(matches!(shell.selected(id, Some(&controls), Some(group))?,
                    Some(Choice::Native { offset, .. }) if offset == id - FIRST));
                files::guard(&shell, id - FIRST, &policy)?;
            }
            // Filtering a duplicate ID cannot prove which alias would run,
            // not even after only the second slot remains in the HMENU.
            siblings(child, [3, 3, 5, 7])?;
            filter.init(child)?;
            assert!(!filter.allowed(3));
            filter.init(child)?;
            assert!(!filter.allowed(3));
            assert!(files::guard(&shell, 3, &policy).is_err()); // empty
            counts.changed.set(true);
            assert!(files::guard(&shell, 1, &policy).is_err()); // delete
            Ok(())
        })?;
        drop(filter);
        // A reset applies on the next query, never by restoring stale slots.
        let mut prefs = session.current();
        prefs.menu_organization = true;
        prefs.hidden.clear();
        session.commit(prefs)?;
        siblings(child, [3, 6, 5, 7])?;
        let mut filter = Filter::new(&req, &shell, group.menu, &controls, &policy);
        session.in_menu(|| {
            filter.init(root)?;
            filter.init(child)
        })?;
        assert_eq!(ids()?, [3, 6, 5, 7]);
        assert!([3, 6, 5, 7].into_iter().all(|i| filter.allowed(i)));
        assert_eq!(counts.calls.get(), 0);
        Ok(())
    })
}

#[test]
fn reattached_popup_is_owned_by_its_live_parent() -> AppResult<()> {
    crate::check::menus::private(|| {
        let item = Bound::item("test".into(), None);
        let req = request(&item);
        let policy = policy(&req)?;
        let session = Session::new(false, false);
        let (shell, _) = menu()?;
        let root = shell.popup.0;
        let child = unsafe { GetSubMenu(root, 1) };
        unsafe { AppendMenuW(child, MF_STRING, 3, w!("解压")) }.map_err(error)?;
        let scope = visibility::scope(req.items);
        let top = visibility::identify(scope, &visibility::Path::default(), &entries(&shell)?);
        let mut prefs = session.current();
        prefs.menu_organization = true;
        prefs
            .hidden
            .insert((scope, top[1].as_ref().unwrap().key.clone()));
        session.commit(prefs)?;
        let controls = files::Session::attach(&shell, &policy, false)?;
        let group = manager::Group::attach(&shell, &req, Some(&policy), false)?;
        let mut filter = Filter::new(&req, &shell, group.menu, &controls, &policy);
        session.in_menu(|| -> AppResult<()> {
            filter.init(root)?;
            assert!(!filter.allowed(3));
            unsafe {
                InsertMenuW(
                    root,
                    0,
                    MF_BYPOSITION | MF_POPUP,
                    child.0 as _,
                    w!("新分组"),
                )
            }
            .map_err(error)?;
            filter.init(root)?;
            filter.init(child)?;
            assert!(filter.allowed(3));
            // A second detach, followed by reattachment at uninit, when
            // the filter won't see another WM_INITMENUPOPUP.
            unsafe {
                RemoveMenu(root, 0, MF_BYPOSITION).map_err(error)?;
                AppendMenuW(root, MF_POPUP, child.0 as _, w!("7-Zip")).map_err(error)?;
            }
            filter.init(root)?;
            assert!(!filter.allowed(3));
            unsafe { AppendMenuW(root, MF_POPUP, child.0 as _, w!("新分组")) }.map_err(error)?;
            Ok(())
        })?;
        drop(filter);
        assert_eq!(layout::ids(child)?, [3]);
        drop(shell);
        assert!(!unsafe { IsMenu(child) }.as_bool());
        Ok(())
    })
}

#[test]
fn anonymous_background_leaf_has_no_compatibility_detour() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = Bound::item("test".into(), None);
        let mut req = Request {
            items: &[],
            ..request(&dir)
        };
        let policy = policy(&req)?;
        let (shell, counts) = menu()?;
        for mode in Mode::ALL
            .into_iter()
            .filter(|&mode| crate::menu::presenter::Style::for_mode(mode).is_some())
        {
            req.mode = mode;
            let list = Catalog::new(&req, &shell, &policy)?;
            let leaf = list.rows.iter().find(|r| r.label == "数字扩展").unwrap();
            assert!(!leaf.enabled && leaf.command.is_none() && leaf.lazy.is_none());
            assert!(
                list.rows
                    .iter()
                    .any(|r| r.label.contains("Everything") && r.enabled)
            );
            assert!(
                list.rows
                    .iter()
                    .any(|r| r.label == "7-Zip" && r.enabled && r.lazy.is_some())
            );
        }
        let controls = files::Session::attach(&shell, &policy, true)?;
        assert!(!entries(&shell)?.iter().find(|r| r.id == 1).unwrap().enabled);
        assert!(controls.resolve(&shell, 1).is_err());
        assert!(files::guard(&shell, 0, &policy).is_err());
        assert_eq!(counts.calls.get(), 0);
        Ok(())
    })
}
