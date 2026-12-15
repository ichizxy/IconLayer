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
fn bounded_storage_roundtrips_every_option_but_rejects_private_strings() -> AppResult<()> {
    for mode in [menu::Mode::Native, menu::Mode::Builtin, menu::Mode::Custom] {
        for size in [
            None,
            Some(IconSize::Small),
            Some(IconSize::Medium),
            Some(IconSize::Large),
        ] {
            let prefs = Preferences {
                mode,
                material: MenuMaterial::Default,
                design: Design::default(),
                wallpaper_blur: size.is_some(),
                size,
                label_style: LabelStyle::Native,
                label_font: LabelFont::default(),
                show_labels: true,
                badges: mode != menu::Mode::Builtin,
                checkboxes: size.is_none(),
                hidden: MenuScope::ALL.map(|s| (s, KEY.into())).into(),
                organization: Organization::default(),
            };
            for label_style in [LabelStyle::Native, LabelStyle::Light, LabelStyle::Dark] {
                for material in [
                    MenuMaterial::Default,
                    MenuMaterial::Cloud,
                    MenuMaterial::Acrylic,
                    MenuMaterial::Glass,
                ] {
                    for design in Design::ALL {
                        let prefs = Preferences {
                            label_style,
                            material,
                            design,
                            ..prefs.clone()
                        };
                        assert_eq!(store::decode(&store::encode(&prefs)?)?, prefs);
                    }
                }
            }
        }
    }
    let mut prefs = Preferences::default();
    let valid = store::encode(&prefs)?;
    prefs
        .hidden
        .insert((MenuScope::File, r"C:\personal\private.txt".into()));
    assert!(store::encode(&prefs).is_err());
    for corrupt in [
        valid.replace("IconLayer 1", "IconLayer 2"),
        valid.replace("day", "unknown"),
        valid.replace("system", "tiny"),
        valid.replace("true", "yes"),
        format!("{valid}labels unknown\n"),
        format!("{valid}labels light\nlabels dark\n"),
        format!("{valid}material unknown\n"),
        format!("{valid}material cloud\nmaterial glass\n"),
        format!("{valid}wallpaper-blur true\n"),
        format!("{valid}wallpaper-blur\nwallpaper-blur\n"),
        format!("{valid}labels-hidden\nwallpaper-blur\n"),
        format!("{valid}labels-hidden\nlabels-hidden\n"),
        format!("{valid}font @宋体\n"),
        format!("{valid}font \n"),
        format!("{valid}font a\tb\n"),
        format!("{valid}font {}\n", "a".repeat(32)),
        format!("{valid}font Arial\nfont 宋体\n"),
        format!("{valid}points 5\n"),
        format!("{valid}points 25\n"),
        format!("{valid}points 9.5\n"),
        format!("{valid}points 10\npoints 11\n"),
        format!("{valid}hide file private.txt\n"),
        format!("{valid}hide file {KEY}\nhide file {KEY}\n"),
    ] {
        assert!(store::decode(&corrupt).is_err());
    }
    Ok(())
}

#[test]
fn v1_label_overrides_are_independent_and_preserve_menu_rules() -> AppResult<()> {
    let v1 = format!(
        "IconLayer 1\nmode night\nsize large\nbadges false\ncheckboxes true\nlabels dark\nmaterial glass\nhide file {KEY}\nmenu file\n{KEY}\nend\n"
    );
    let old = store::decode(&v1)?;
    assert_eq!(old.design, Design::Island);
    assert!(!old.wallpaper_blur);
    assert!(old.show_labels);
    assert_eq!(old.label_font, LabelFont::default());
    for show_labels in [true, false] {
        for family in [None, Some("等线"), Some("Microsoft YaHei UI")] {
            for points in [None, Some(6), Some(24)] {
                let mut p = Preferences {
                    label_font: LabelFont {
                        family: family.map(str::to_owned),
                        points,
                    },
                    show_labels,
                    ..old.clone()
                };
                assert_eq!(store::decode(&store::encode(&p)?)?, p);
                p.wallpaper_blur = true;
                let enabled = store::encode(&p)?;
                assert!(enabled.contains("\nwallpaper-blur\n"));
                assert_eq!(store::decode(&enabled)?, p);
                p.wallpaper_blur = false;
                p.show_labels = true;
                p.label_font = LabelFont::default();
                assert_eq!(store::encode(&p)?, v1);
            }
        }
    }
    let mut invalid = old;
    invalid.label_font.family = Some("x\nhide file k0102030405060708".into());
    assert!(store::encode(&invalid).is_err());
    Ok(())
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
fn existing_hidden_items_survive_style_changes_and_return_to_native() -> AppResult<()> {
    let v1 = format!(
        "IconLayer 1\nmode night\nsize large\nbadges false\ncheckboxes true\nhide file {KEY}\n"
    );
    let mut prefs = store::decode(&v1)?;
    assert_eq!(prefs.label_style, LabelStyle::Native);
    assert_eq!(prefs.material, MenuMaterial::Default);
    prefs.label_style = LabelStyle::Dark;
    let mut reopened = store::decode(&store::encode(&prefs)?)?;
    assert_eq!(reopened, prefs);
    reopened.label_style = LabelStyle::Native;
    assert_eq!(store::encode(&reopened)?, v1);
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
