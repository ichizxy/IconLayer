use super::*;
use std::fs;

mod grouping;

const KEY: &str = "k0123456789abcdef";

#[test]
fn stable_theme_ids_and_first_run_are_independent_of_legacy_defaults() {
    assert_eq!(Design::LEGACY.map(Design::id), ["island", "deck", "index"]);
    assert_eq!(
        Design::ALL.map(Design::id),
        ["island", "deck", "index", "frost", "liquid"]
    );
    for design in Design::ALL {
        assert_eq!(Design::from_id(design.id()), Some(design));
        assert_eq!(
            design.capabilities().wallpaper_blur,
            design == Design::Frost
        );
    }
    assert_eq!(Design::Frost.label(), "霜璃");
    assert_eq!(Design::Liquid.label(), "液态");
    assert_eq!(Design::Liquid.family(), ui_core::Family::Island);
    assert_eq!(Design::default(), Design::Island);
    assert_eq!(Session::new(false, true).current().design, Design::Frost);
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
fn design_is_scoped_and_unknown_or_duplicate_designs_are_not_replaced() -> AppResult<()> {
    crate::check::isolate();
    let root = crate::fixture::fresh_dir("settings-design")?;
    let open = || Session::fixture(root.clone());
    let deck = open();
    let index = Session::new(false, true);
    deck.commit(Preferences {
        design: Design::Deck,
        material: MenuMaterial::Glass,
        mode: menu::Mode::Custom,
        ..deck.current()
    })?;
    index.commit(Preferences {
        design: Design::Index,
        ..index.current()
    })?;
    assert_eq!(open().current(), deck.current());
    deck.in_menu(|| {
        assert_eq!(menu_design(), Design::Deck);
        assert_eq!(menu_material(), MenuMaterial::Glass);
        index.in_menu(|| {
            assert_eq!(menu_design(), Design::Index);
            assert_eq!(menu_material(), MenuMaterial::Default);
        });
        assert_eq!(menu_design(), Design::Deck);
    });
    assert_eq!(menu_design(), Design::Island);

    let path = root.join("IconLayer/settings.txt");
    let valid = fs::read_to_string(&path).unwrap();
    assert!(valid.ends_with("design deck\n"));
    for invalid in [
        "design future",
        "design deck\ndesign index",
        "design deck\ndesign deck",
    ] {
        let corrupt = valid.replace("design deck", invalid);
        fs::write(&path, &corrupt).unwrap();
        for session in [&deck, &open()] {
            let before = session.current();
            assert!(session.commit(index.current()).is_err());
            assert_eq!(session.current(), before);
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);
    }
    Ok(())
}

#[test]
fn settings_are_lazy_private_atomic_and_reopened_without_paths() -> AppResult<()> {
    crate::check::isolate();
    assert!(!store::personal());
    let root = crate::fixture::fresh_dir("settings")?;
    let path = root.join("IconLayer/settings.txt");
    let open = || Session::open(Some(store::Store::open(root.clone())), false);
    let first = open();
    let stale = open();
    assert_eq!(first.current().mode, menu::Mode::Builtin);
    assert_eq!(first.current().design, Design::Frost);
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
        mode: menu::Mode::Custom,
        material: MenuMaterial::Cloud,
        size: Some(IconSize::Large),
        badges: false,
        ..first.current()
    };
    prefs.hidden.insert((item.scope, item.key.clone()));
    first.commit(prefs.clone())?;
    let disk = fs::read_to_string(&path).unwrap();
    assert!(!disk.contains("private") && !disk.contains("Sensitive"));
    assert!(disk.lines().any(|line| line == "design frost"));
    assert!(stale.commit(Preferences::default()).is_err());
    assert_eq!(open().current(), prefs);
    first.in_menu(|| {
        assert_eq!(menu_material(), MenuMaterial::Cloud);
        assert!(hidden(item.scope, KEY));
        assert!(!hidden(MenuScope::Multiple, KEY));
        stale.in_menu(|| {
            assert_eq!(menu_material(), MenuMaterial::Default);
            assert!(!hidden(item.scope, KEY));
        });
        assert_eq!(menu_material(), MenuMaterial::Cloud);
        assert!(hidden(item.scope, KEY));
    });
    assert_eq!(menu_material(), MenuMaterial::Default);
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

    crate::check::isolate();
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
    crate::check::isolate();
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
    crate::check::isolate();
    let root = crate::fixture::fresh_dir("settings-overrides")?;
    let open = || Session::fixture(root.clone());
    let session = open();

    // No settings file yet: a CLI mode must not become the saved default.
    session.start_view(menu::Mode::Custom, None);
    let mut effective = session.current();
    effective.size = Some(IconSize::Large);
    session.commit(effective.clone())?;
    let mut saved = Preferences {
        size: Some(IconSize::Large),
        ..Default::default()
    };
    assert_eq!(open().current(), saved);
    assert_eq!(session.current(), effective);

    // Neither the fallback nor the launch option is a change by the user.
    let session = open();
    session.start_view(menu::Mode::Native, None);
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
    effective.mode = menu::Mode::Custom;
    session.commit(effective.clone())?;
    saved.mode = menu::Mode::Custom;
    assert_eq!(open().current(), saved);
    effective.size = Some(IconSize::Small);
    session.commit(effective.clone())?;
    assert_eq!(open().current(), effective);
    println!(
        "{} CLI and fallback isolated; explicit edits persisted",
        crate::fixture::evidence(&root)
    );
    Ok(())
}
