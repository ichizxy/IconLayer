use super::*;
use std::fs;

mod grouping;

const KEY: &str = "k0123456789abcdef";

#[test]
fn one_theme_choice_drives_storage_and_rendering() {
    assert_eq!(Mode::ALL.map(Mode::design), Design::ALL);
    let originals = [Mode::Builtin, Mode::Custom, Mode::Native];
    assert_eq!(originals.map(Mode::label), ["白天", "黑夜", "原生"]);
    for mode in originals {
        assert_eq!(
            mode.design().capabilities().wallpaper_blur,
            mode != Mode::Native
        );
    }
    assert_eq!(
        Session::new(false, true).current().mode.design(),
        Design::Day
    );
}

#[test]
fn popup_context_is_scoped_to_its_owner_and_latest_query() {
    let a = Session::new(false, true);
    let b = Session::new(false, true);
    let list = |s: &Session| catalog::directory(&s.catalog);
    assert!(list(&a).observed.is_empty());
    let folder = MenuScope::Folder;
    let entry = |key: &str| MenuEntry {
        scope: folder,
        key: key.into(),
        label: key.into(),
        trail: Vec::new(),
        origin: Default::default(),
    };
    a.in_menu(|| {
        menu_scope(folder);
        observe_menu(&[entry("earlier"), entry("common")]);
    });
    a.in_menu(|| {
        menu_scope(folder);
        observe_menu(&[entry("common"), entry("new")]);
        b.in_menu(|| {
            menu_scope(MenuScope::File);
            assert_eq!(list(&a).initial, None);
            assert_eq!(list(&b).initial, Some(MenuScope::File));
        });
        let visible = list(&a);
        assert_eq!(visible.initial, Some(folder));
        assert_eq!(
            visible
                .entries
                .iter()
                .filter(|e| e.scope == folder)
                .map(|e| e.key.as_str())
                .collect::<Vec<_>>(),
            ["common", "new", "earlier"]
        );
    });
    assert_eq!(list(&a).initial, None);
    assert_eq!(list(&a).observed, [folder].into());
}

#[test]
fn invalid_legacy_records_are_preserved() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("settings-design")?;
    let open = || Session::fixture(root.clone());
    let night = open();
    let day = Session::new(false, true);
    night.commit(Preferences {
        mode: Mode::Custom,
        ..night.current()
    })?;
    assert_eq!(open().current(), night.current());
    let path = root.join("IconLayer/settings.txt");
    let valid = fs::read_to_string(&path).unwrap();
    assert!(valid.contains("\nmode night\n") && !valid.contains("design "));
    for invalid in [
        "material unknown",
        "material acrylic\nmaterial glass",
        "design future",
        "design deck\ndesign index",
        "design deck\ndesign deck",
    ] {
        let corrupt = format!("{valid}{invalid}\n");
        fs::write(&path, &corrupt).unwrap();
        for session in [&night, &open()] {
            let before = session.current();
            assert!(session.commit(day.current()).is_err());
            assert_eq!(session.current(), before);
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);
    }
    Ok(())
}

#[test]
fn settings_are_lazy_private_atomic_and_reopened_without_paths() -> AppResult<()> {
    crate::session::isolate();
    assert!(!crate::session::personal());
    let root = crate::fixture::fresh_dir("settings")?;
    let path = root.join("IconLayer/settings.txt");
    let open = || Session::open(Some(store::Store::open(root.clone())), false);
    let first = open();
    let stale = open();
    assert_eq!(first.current().mode, Mode::Builtin);
    assert!(!first.current().checkboxes && first.current().badges);
    assert!(!path.parent().unwrap().exists());
    let item = MenuEntry {
        scope: MenuScope::File,
        key: KEY.into(),
        label: "Open private.txt".into(),
        trail: vec!["Sensitive folder".into()],
        origin: Default::default(),
    };
    first.in_menu(|| observe_menu(std::slice::from_ref(&item)));
    assert!(!path.parent().unwrap().exists());
    let mut prefs = Preferences {
        mode: Mode::Custom,
        size: Some(IconSize::Large),
        badges: false,
        ..first.current()
    };
    prefs.menu_organization = true;
    prefs.hidden.insert((item.scope, item.key.clone()));
    first.commit(prefs.clone())?;
    let disk = fs::read_to_string(&path).unwrap();
    assert!(!disk.contains("private") && !disk.contains("Sensitive"));
    assert!(disk.lines().any(|line| line == "mode night"));
    assert!(stale.commit(Preferences::default()).is_err());
    assert_eq!(open().current(), prefs);
    first.in_menu(|| {
        assert!(hidden(item.scope, KEY));
        assert!(!hidden(MenuScope::Multiple, KEY));
        stale.in_menu(|| {
            assert!(!hidden(item.scope, KEY));
        });
        assert!(hidden(item.scope, KEY));
    });
    assert!(!hidden(item.scope, KEY));
    let reopened = open();
    let label = || {
        catalog::directory(&reopened.catalog)
            .entries
            .into_iter()
            .find(|entry| entry.scope == item.scope && entry.key == item.key)
            .map(|entry| entry.label)
    };
    assert_eq!(label(), None);
    assert_eq!(catalog::directory(&reopened.catalog).unknown, prefs.hidden);
    reopened.in_menu(|| observe_menu(std::slice::from_ref(&item)));
    assert_eq!(label(), Some(item.label));
    assert!(catalog::directory(&reopened.catalog).unknown.is_empty());
    reopened.commit(Preferences::default())?;
    assert_eq!(open().current(), Preferences::default());
    println!(
        "fixture={} atomic replace, scope isolation, dynamic labels in memory only",
        crate::fixture::evidence(&path)
    );
    fs::write(&path, "IconLayer 2\n").unwrap();
    assert!(open().commit(prefs).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "IconLayer 2\n");
    Ok(())
}

#[test]
fn writer_and_rename_failures_preserve_the_old_session_and_foreign_files() -> AppResult<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    crate::session::isolate();
    assert!(store::Store::daily().is_err());
    let root = crate::fixture::fresh_dir("settings-writer")?;
    let session = Session::fixture(root.clone());
    let original = Preferences::default();
    session.commit(original.clone())?;
    let next = Preferences {
        badges: !original.badges,
        ..original.clone()
    };
    let dir = root.join("IconLayer");
    let path = dir.join("settings.txt");
    let lock = dir.join("settings.lock");
    let foreign = dir.join("settings-other.tmp");
    let saved = fs::read(&path).unwrap();
    fs::write(&foreign, b"another stage").unwrap();
    fs::write(&lock, b"another writer").unwrap();
    assert!(session.commit(next.clone()).is_err());
    assert_eq!(session.current(), original);
    assert_eq!(fs::read(&path).unwrap(), saved);
    assert_eq!(fs::read(&lock).unwrap(), b"another writer");
    fs::remove_file(lock).unwrap();

    // Permit the version check but deny replacement of the old file.
    let reader = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&path)
        .unwrap();
    assert!(session.commit(next.clone()).is_err());
    assert_eq!(session.current(), original);
    assert_eq!(fs::read(&path).unwrap(), saved);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    drop(reader);
    session.commit(next.clone())?;
    assert_eq!(Session::fixture(root).current(), next);
    assert_eq!(fs::read(foreign).unwrap(), b"another stage");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    Ok(())
}

#[test]
fn oversized_or_non_utf8_records_are_never_replaced_by_a_fresh_or_stale_session() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("settings-damaged")?;
    let open = || Session::fixture(root.clone());
    let stale = open();
    stale.commit(Preferences::default())?;
    let path = root.join("IconLayer/settings.txt");
    let changed = Preferences {
        badges: false,
        ..stale.current()
    };
    for bytes in [
        b"IconLayer 1\n\xff".to_vec(),
        vec![b'a'; desktop_settings::codec::LIMIT as usize + 1],
    ] {
        fs::write(&path, &bytes).map_err(|e| e.to_string())?;
        for session in [&stale, &open()] {
            let before = session.current();
            assert!(session.commit(changed.clone()).is_err());
            assert_eq!(session.current(), before);
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }
    Ok(())
}

#[test]
fn temporary_mode_and_fallback_size_never_leak_into_unrelated_saves() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("settings-overrides")?;
    let open = || Session::fixture(root.clone());
    let session = open();

    // No settings file yet: a CLI mode must not become the saved default.
    session.start_view(Mode::Custom, None);
    let mut effective = session.current();
    effective.size = Some(IconSize::Large);
    effective.grid_spacing = Some((69, 101));
    session.commit(effective.clone())?;
    let mut saved = Preferences {
        size: Some(IconSize::Large),
        grid_spacing: Some((69, 101)),
        ..Default::default()
    };
    assert_eq!(open().current(), saved);
    assert_eq!(session.current(), effective);

    // Neither the fallback nor the launch option is a change by the user.
    let session = open();
    session.start_view_with_grid(Mode::Native, None, None);
    let mut effective = session.current();
    effective.badges = false;
    effective.label_style = LabelStyle::Light;
    effective.checkboxes = false;
    effective.hidden.insert((MenuScope::File, KEY.into()));
    session.commit(effective.clone())?;
    saved.badges = false;
    saved.label_style = LabelStyle::Light;
    saved.checkboxes = false;
    saved.hidden = effective.hidden.clone();
    assert_eq!(open().current(), saved);
    assert_eq!(session.current(), effective);

    // Deliberate choices still replace each preference independently.
    effective.mode = Mode::Custom;
    session.commit(effective.clone())?;
    saved.mode = Mode::Custom;
    assert_eq!(open().current(), saved);
    effective.size = Some(IconSize::Small);
    effective.grid_spacing = Some((72, 84));
    session.commit(effective.clone())?;
    assert_eq!(open().current(), effective);
    effective.grid_spacing = None;
    session.commit(effective.clone())?;
    assert_eq!(open().current(), effective);
    println!(
        "{} CLI and fallback isolated; explicit edits persisted",
        crate::fixture::evidence(&root)
    );
    Ok(())
}

#[test]
fn popup_snapshot_gates_all_rules_and_survives_nested_edits() -> AppResult<()> {
    let session = Session::new(false, true);
    let mut prefs = session.current();
    for scope in MenuScope::ALL {
        prefs.hidden.insert((scope, KEY.to_owned()));
        prefs.create_folder(scope, &[KEY.to_owned()], None, "工具")?;
    }
    for renderer in [MenuRenderer::Native, MenuRenderer::Custom] {
        prefs.menu_renderer = renderer;
        prefs.menu_organization = true;
        prefs.desktop_submenu = false;
        session.commit(prefs.clone())?;
        assert_eq!(
            session.menu_mode() == Mode::Native,
            renderer == MenuRenderer::Native
        );
        session.in_menu(|| -> AppResult<()> {
            assert_eq!(desktop_submenu(), Some(false));
            Session::new(false, true).with_management(|| {
                assert_eq!(desktop_submenu(), Some(true));
                assert!(!hidden(MenuScope::Desktop, KEY));
            });
            assert_eq!(desktop_submenu(), Some(false));
            assert!(hidden(MenuScope::Desktop, KEY));
            prefs.menu_organization = false;
            prefs.desktop_submenu = true;
            session.commit(prefs.clone())?;
            assert!(!session.menu_organization_enabled());
            session.in_menu(|| {
                assert!(!menu_organization_enabled());
                assert_eq!(desktop_submenu(), Some(true));
                for scope in MenuScope::ALL {
                    assert!(!hidden(scope, KEY) && !organized(scope));
                    assert!(arrangement(scope, &[KEY.into()]).is_none());
                }
            });
            assert!(menu_organization_enabled());
            assert_eq!(desktop_submenu(), Some(false));
            for scope in MenuScope::ALL {
                assert!(hidden(scope, KEY) && organized(scope));
                assert!(arrangement(scope, &[KEY.into()]).is_some());
            }
            Ok(())
        })?;
        assert_eq!(session.current(), prefs);
        assert!(!menu_organization_enabled());
    }
    Ok(())
}

#[test]
fn migration_is_lazy_recoverable_and_does_not_store_cli_overrides() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("settings-migrate")?;
    let dir = root.join("IconLayer");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("settings.txt");
    let backup = dir.join("settings-v1.txt");
    let original = format!(
        "IconLayer 1\r\nmode night\r\nsize small\r\nbadges false\r\ncheckboxes true\r\nhide file {KEY}\r\n"
    );
    fs::write(&path, &original).unwrap();
    let open = || Session::fixture(root.clone());
    let s = open();
    let saved = s.current();
    assert!(s.needs_migration() && saved.menu_organization);
    assert_eq!(s.menu_mode(), Mode::Custom);
    s.in_menu(|| assert!(hidden(MenuScope::File, KEY)));
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(!backup.exists());
    s.start_menu(Some(MenuRenderer::Native), Some(false));
    assert_eq!(s.menu_mode(), Mode::Native);
    s.in_menu(|| assert!(!hidden(MenuScope::File, KEY)));
    fs::write(&backup, "existing").unwrap();
    assert!(s.commit(s.current()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(fs::read_to_string(&backup).unwrap(), "existing");
    fs::remove_file(&backup).unwrap();
    s.commit(s.current())?;
    assert!(!s.needs_migration());
    assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    assert_eq!(open().current(), saved);
    s.commit(Preferences {
        mode: Mode::Builtin,
        ..s.current()
    })?;
    assert_eq!(
        open().current(),
        Preferences {
            mode: Mode::Builtin,
            ..saved
        }
    );
    assert_eq!(s.menu_mode(), Mode::Native);
    Ok(())
}

#[test]
fn v3_requires_explicit_save_preserves_original_and_never_overwrites_a_backup() -> AppResult<()> {
    use desktop_settings::UserAction;
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("settings-v3")?;
    let open = || store::Store::open(root.clone());
    let path = root.join("IconLayer/settings.txt");
    let backup = path.with_file_name("settings-v2.txt");
    let mut base = Preferences::default();
    base.hidden.insert((MenuScope::Other, KEY.into()));
    open()?.save(&base)?;
    let old = fs::read(&path).unwrap();
    let mut store = open()?;
    let mut next = store.record().unwrap().clone();
    next.add_user(
        MenuScope::Desktop,
        &[],
        None,
        "测试",
        UserAction::Application(r"C:\Test.exe".into()),
    )?;
    assert_eq!(fs::read(&path).unwrap(), old);
    assert!(!backup.exists());
    fs::write(&backup, b"conflict").unwrap();
    assert!(store.save(&next).is_err());
    assert_eq!(fs::read(&backup).unwrap(), b"conflict");
    assert_eq!(fs::read(&path).unwrap(), old);
    fs::write(&backup, &old).unwrap();
    store.save(&next)?;
    assert_eq!(open()?.record(), Some(&next));
    store.save(&base)?;
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .starts_with("IconLayer 3\n")
    );
    store.save(&next)?;
    assert_eq!(fs::read(&backup).unwrap(), old);
    for invalid in ["IconLayer 3\n", "IconLayer 4\n"] {
        fs::write(&path, invalid).unwrap();
        assert!(open().is_err());
        assert!(store.save(&base).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
    }
    fs::write(&path, &old).unwrap();
    assert_eq!(open()?.record(), Some(&base));
    Ok(())
}
