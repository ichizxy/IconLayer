use super::*;

const KEY: &str = "k0123456789abcdef";

#[test]
fn registered_modes_resolve_system_colors_and_preserve_legacy_ids() {
    use ColorScheme::{Dark, Light};
    let originals = [Mode::Builtin, Mode::Custom, Mode::Native];
    assert_eq!(originals.map(Mode::id), ["day", "night", "native"]);
    assert_eq!(
        originals.map(Mode::fixed_scheme),
        [Some(Light), Some(Dark), None]
    );
    assert_eq!(Mode::ALL.map(Mode::design), Design::ALL);
    for system in [Light, Dark] {
        for mode in Mode::ALL {
            assert_eq!(
                mode.resolve_scheme(system) == Dark,
                mode.design().dark(system == Dark)
            );
        }
        assert_eq!(
            originals.map(|mode| mode.resolve_scheme(system)),
            [Light, Dark, system]
        );
    }
}

#[test]
fn bounded_storage_roundtrips_every_option_but_rejects_private_strings() -> AppResult<()> {
    for mode in Mode::ALL {
        for size in [
            None,
            Some(IconSize::Small),
            Some(IconSize::Medium),
            Some(IconSize::Large),
        ] {
            let prefs = Preferences {
                collection: Default::default(),
                mode,
                menu_renderer: MenuRenderer::Native,
                menu_organization: false,
                desktop_submenu: false,
                wallpaper_blur: size.is_some(),
                size,
                grid_spacing: size.map(|_| (73, 107)),
                icons: Default::default(),
                label_style: LabelStyle::Native,
                label_font: LabelFont::default(),
                show_labels: true,
                badges: mode != Mode::Builtin,
                checkboxes: size.is_none(),
                hidden: MenuScope::ALL.map(|s| (s, KEY.into())).into(),
                organization: Organization::default(),
            };
            for label_style in [LabelStyle::Native, LabelStyle::Light, LabelStyle::Dark] {
                let prefs = Preferences {
                    label_style,
                    ..prefs.clone()
                };
                assert_eq!(codec::decode(&codec::encode(&prefs)?)?, prefs);
            }
        }
    }
    let mut prefs = Preferences::default();
    let valid = codec::encode(&prefs)?;
    prefs
        .hidden
        .insert((MenuScope::File, r"C:\personal\private.txt".into()));
    assert!(codec::encode(&prefs).is_err());
    for corrupt in [
        valid.replace("IconLayer 2", "IconLayer 3"),
        valid.replace("native off", "unknown off"),
        valid.replace("native off", "native yes"),
        valid.replace("native off", "native off\npopup custom on"),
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
        assert!(codec::decode(&corrupt).is_err());
    }
    Ok(())
}

#[test]
fn v1_label_overrides_are_independent_and_preserve_menu_rules() -> AppResult<()> {
    let v1 = format!(
        "IconLayer 1\nmode night\nsize large\nbadges false\ncheckboxes true\nlabels dark\nhide file {KEY}\nmenu file\n{KEY}\nend\n"
    );
    let old = codec::decode(&v1)?;
    assert_eq!(old.mode.design(), Design::Night);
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
                assert_eq!(codec::decode(&codec::encode(&p)?)?, p);
                p.wallpaper_blur = true;
                let enabled = codec::encode(&p)?;
                assert!(enabled.contains("\nwallpaper-blur\n"));
                assert_eq!(codec::decode(&enabled)?, p);
                p.wallpaper_blur = false;
                p.show_labels = true;
                p.label_font = LabelFont::default();
                assert_eq!(codec::encode(&p)?, migrated(&v1));
            }
        }
    }
    let mut invalid = old;
    invalid.label_font.family = Some("x\nhide file k0102030405060708".into());
    assert!(codec::encode(&invalid).is_err());
    Ok(())
}

#[test]
fn existing_hidden_items_survive_style_changes_and_return_to_native() -> AppResult<()> {
    let v1 = format!(
        "IconLayer 1\nmode night\nsize large\nbadges false\ncheckboxes true\nhide file {KEY}\n"
    );
    let mut prefs = codec::decode(&v1)?;
    assert_eq!(prefs.label_style, LabelStyle::Native);
    prefs.label_style = LabelStyle::Dark;
    let mut reopened = codec::decode(&codec::encode(&prefs)?)?;
    assert_eq!(reopened, prefs);
    reopened.label_style = LabelStyle::Native;
    assert_eq!(codec::encode(&reopened)?, migrated(&v1));
    Ok(())
}

fn migrated(old: &str) -> String {
    let renderer = if old.contains("\nmode native\n") {
        "native"
    } else {
        "custom"
    };
    let organize = if old.contains("\nhide ") || old.contains("\nmenu ") {
        "on"
    } else {
        "off"
    };
    old.replace("IconLayer 1", "IconLayer 2")
        .replace("\nsize ", &format!("\npopup {renderer} {organize}\nsize "))
}

#[test]
fn popup_choices_roundtrip_independently_from_rules_and_theme() -> AppResult<()> {
    let hide = format!("hide file {KEY}\n");
    let tree = format!("menu file\n{KEY}\nend\n");
    for mode in Mode::ALL {
        for commands in ["", &hide, &tree, &format!("{hide}{tree}")] {
            let source = format!("{}{commands}", V1.replace("day", mode.id()));
            let mut prefs = codec::decode(&source)?;
            assert_eq!(codec::encode(&prefs)?, migrated(&source));
            assert_eq!(prefs.menu_organization, !commands.is_empty());
            assert_eq!(prefs.menu_renderer.resolve(mode, false), mode);
            for renderer in [MenuRenderer::Native, MenuRenderer::Custom] {
                for enabled in [false, true] {
                    prefs.menu_renderer = renderer;
                    prefs.menu_organization = enabled;
                    assert_eq!(codec::decode(&codec::encode(&prefs)?)?, prefs);
                    for dark in [false, true] {
                        let effective = prefs.menu_renderer.resolve(mode, dark);
                        assert_eq!(effective == Mode::Native, renderer == MenuRenderer::Native);
                        if renderer == MenuRenderer::Custom {
                            assert_eq!(effective.design().dark(dark), mode.design().dark(dark));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

const V1: &str = "IconLayer 1\nmode day\nsize system\nbadges true\ncheckboxes true\n";

#[test]
fn desktop_grid_roundtrip_and_capacity_fallback() -> AppResult<()> {
    assert_eq!(codec::decode(V1)?.grid_spacing, None);
    let stored = Preferences {
        grid_spacing: Some((48, 256)),
        ..Default::default()
    };
    for keep_v3 in [false, true] {
        let text = codec::encode_version(&stored, keep_v3)?;
        assert_eq!(codec::decode(&text)?, stored);
        let old = text.replace("grid 48 256\n", "");
        assert_eq!(codec::decode(&old)?, Preferences::default());
        for invalid in ["47 256", "80 257", "72", "80 96 0", "48 256\ngrid 80 96"] {
            assert!(codec::decode(&text.replace("48 256", invalid)).is_err());
        }
    }
    let mut active = catalog::Catalog::new(stored.clone());
    active.start_view_with_grid(Mode::Builtin, None, None);
    active.start_view(Mode::Builtin, Some(IconSize::Small));
    let current = active.current();
    let mut edited = current.clone();
    edited.show_labels = false;
    let saved = edited.for_save(current, Some(&stored));
    assert_eq!(saved.grid_spacing, stored.grid_spacing);
    assert!(!saved.show_labels);
    edited.grid_spacing = Some((256, 48));
    assert_eq!(
        edited.for_save(current, Some(&stored)).grid_spacing,
        edited.grid_spacing
    );
    edited.grid_spacing = None;
    assert_eq!(edited.for_save(&stored, Some(&stored)).grid_spacing, None);
    edited.grid_spacing = Some((256, 257));
    assert!(codec::encode(&edited).is_err());
    Ok(())
}

#[test]
fn legacy_pickers_are_read_only_and_never_override_mode() -> AppResult<()> {
    for mode in Mode::ALL {
        let base = V1.replace("day", mode.id());
        let rest = format!("wallpaper-blur\nhide file {KEY}\n");
        let current = format!("{base}{rest}");
        for material in [
            "",
            "material cloud\n",
            "material acrylic\n",
            "material glass\n",
        ] {
            for design in [
                "",
                "design island\n",
                "design deck\n",
                "design index\n",
                "design frost\n",
                "design liquid\n",
            ] {
                let old = format!("{base}{material}{design}{rest}");
                let read = codec::decode(&old)?;
                assert_eq!(read.mode, mode);
                assert_eq!(codec::encode(&read)?, migrated(&current));
            }
        }
    }
    Ok(())
}

#[test]
fn first_run_uses_v1_mode_and_cli_aliases_are_not_file_ids() -> AppResult<()> {
    let initial = Preferences::initial(None, true);
    let legacy = codec::decode(V1)?;
    assert_eq!(initial.menu_renderer, MenuRenderer::Native);
    assert!(!initial.menu_organization);
    assert_eq!(
        legacy,
        Preferences {
            menu_renderer: MenuRenderer::Custom,
            ..initial
        }
    );
    assert_eq!(codec::encode(&legacy)?, migrated(V1));
    assert_eq!(codec::decode(&V1.replace('\n', "\r\n"))?, legacy);
    assert_eq!(codec::decode(V1.trim_end())?, legacy);
    for alias in ["builtin", "custom", "beautified", "DAY", "day ", " day"] {
        assert!(codec::decode(&V1.replace("day", alias)).is_err(), "{alias}");
    }
    for invalid in [
        V1.replace("IconLayer 1", "IconLayer 2"),
        format!("{V1}design future\n"),
        format!("{V1}design frost\ndesign frost\n"),
        format!("{V1}labels-hidden\nmaterial cloud\n"),
        format!("{V1}font 检验\0\n"),
        format!("{V1}\n"),
    ] {
        assert_eq!(codec::decode(&invalid).unwrap_err(), codec::INVALID);
    }
    Ok(())
}

#[test]
fn inclusive_capacity_counts_utf8_bytes_in_both_directions() -> AppResult<()> {
    // Fill a valid v1 record exactly. The remaining bytes are a multibyte face
    // name, so one more ASCII byte still fits the UTF-16 face-name limit.
    let header = format!("{V1}font \n");
    let available = codec::V1_LIMIT as usize - header.len();
    let hide_len = format!("hide file {KEY}\n").len();
    let name = format!("中{}", "a".repeat(available % hide_len - "中".len()));
    let mut text = format!("{V1}font {name}\n");
    for i in 0..available / hide_len {
        text.push_str(&format!("hide file k{i:016x}\n"));
    }
    assert_eq!(text.len(), 256 * 1024);
    let mut prefs = codec::decode(&text)?;
    assert_eq!(codec::encode(&prefs)?, migrated(&text));
    prefs.menu_organization = false;
    assert!(!prefs.desktop_submenu);
    prefs.desktop_submenu = true;
    prefs.grid_spacing = Some((256, 256));
    assert_eq!(codec::decode(&codec::encode(&prefs)?)?, prefs);
    assert_eq!(codec::encode(&prefs)?.len(), codec::LIMIT as usize);
    let oversized = text.replace(&name, &format!("{name}a"));
    assert_eq!(oversized.len(), text.len() + 1);
    assert!(oversized.chars().count() < text.len());
    assert!(codec::decode(&oversized).is_err());
    prefs.label_font.family = Some(format!("{name}a"));
    prefs.label_font.validate()?;
    assert_eq!(
        codec::encode(&prefs).unwrap_err(),
        "设置超过容量上限，未应用更改"
    );
    Ok(())
}

#[test]
fn a_native_leaf_needs_a_distinct_bounded_route_inside_a_folder() -> AppResult<()> {
    let record = |depth: usize| {
        let path = (0..depth)
            .map(|i| format!("k{i:016x}"))
            .collect::<Vec<_>>()
            .join(" ");
        format!("{V1}menu file\ng0001 工具\nchild {path} {KEY}\nend\nend\n")
    };
    for depth in [1, 11] {
        let valid = record(depth);
        assert_eq!(codec::encode(&codec::decode(&valid)?)?, migrated(&valid));
    }
    for invalid in [
        record(0),
        record(12),
        record(2).replace("k0000000000000001", "k0000000000000000"),
        record(1).replace("k0000000000000000", KEY),
        format!("{V1}menu file\nchild k0000000000000000 {KEY}\nend\n"),
    ] {
        assert!(codec::decode(&invalid).is_err(), "{invalid}");
    }
    Ok(())
}

#[test]
fn launch_overrides_merge_independently_of_checkbox_defaults_and_unrelated_edits() {
    let saved = Preferences {
        size: Some(IconSize::Large),
        mode: Mode::Native,
        ..Default::default()
    };
    assert!(!Preferences::initial(None, false).checkboxes);
    assert_eq!(Preferences::initial(Some(&saved), false), saved);
    let current = Preferences {
        mode: Mode::Custom,
        size: None,
        ..saved.clone()
    };
    for mode in [current.mode, Mode::Builtin] {
        for size in [current.size, Some(IconSize::Small)] {
            let edited = Preferences {
                mode,
                size,
                badges: false,
                hidden: [(MenuScope::File, KEY.into())].into(),
                ..current.clone()
            };
            for original in [None, Some(&saved)] {
                let disk = edited.for_save(&current, original);
                let baseline = original.cloned().unwrap_or_default();
                assert_eq!(
                    disk,
                    Preferences {
                        mode: if mode == current.mode {
                            baseline.mode
                        } else {
                            mode
                        },
                        size: if size == current.size {
                            baseline.size
                        } else {
                            size
                        },
                        ..edited.clone()
                    }
                );
            }
        }
    }
}

#[test]
fn history_split_keeps_placement_and_never_steals_an_existing_command() -> AppResult<()> {
    let legacy = "k0000000000000001";
    let file = "k0000000000000002";
    let layout = "k0000000000000003";
    let keys = || [(legacy.into(), file.into(), layout.into())];
    let body = format!("{V1}hide desktop {legacy}\nmenu desktop\ng0001 历史\n{legacy}\nend\n");
    for sibling in [String::new(), format!("{file}\n")] {
        let mut prefs = codec::decode(&format!("{body}{sibling}end\n"))?;
        prefs.split_history(keys());
        let placed = if sibling.is_empty() { file } else { legacy };
        let expected = format!(
            "{V1}hide desktop {file}\nhide desktop {layout}\nmenu desktop\ng0001 历史\n{placed}\nend\n{sibling}end\n"
        );
        assert_eq!(codec::encode(&prefs)?, migrated(&expected));
        prefs.split_history(keys());
        assert_eq!(codec::encode(&prefs)?, migrated(&expected));
    }
    Ok(())
}

#[test]
fn user_rules_follow_stable_keys_while_paused_and_reset_only_one_scope() -> AppResult<()> {
    use UserAction::*;
    let mut p = Preferences {
        mode: Mode::Custom,
        desktop_submenu: true,
        ..Default::default()
    };
    let defaults = p.clone();
    let roots = [KEY.to_owned()];
    for scope in MenuScope::ALL {
        assert!(!p.has_menu_rules(scope));
        p.set_menu_style(scope, KEY, Some("新名字"), Some(MenuIcon::Tool))?;
        assert!(p.has_menu_rules(scope) && !p.has_tree(scope));
        let group = p.create_folder(scope, &roots, None, "组")?;
        p.set_menu_style(scope, &group, None, Some(MenuIcon::Folder))?;
        p.move_node(scope, &roots, KEY, Some(&group), None)?;
        let app = p.add_user(
            scope,
            &roots,
            None,
            "应用",
            Application(r"C:\Some App\sample.EXE".into()),
        )?;
        p.set_menu_style(scope, &app, Some("应用"), Some(MenuIcon::Star))?;
        let line = p.add_user(scope, &roots, None, "", Separator)?;
        let dir = p.add_user(
            scope,
            &roots,
            None,
            "目录",
            Folder(r"D:\Some Folder".into()),
        )?;
        let missing = ["k0000000000000001".into()];
        p.move_node(scope, &missing, &app, Some(&group), Some(KEY))?;
        let cmd = Command {
            target: r"C:\Tool.exe".into(),
            args: r#"--literal "a b" %1 & x"#.into(),
        };
        p.edit_user(scope, &app, "我的命令", cmd.clone())?;
        assert_eq!(p.menu_icon(scope, &app), Some(MenuIcon::Star));
        assert!(p.delete_user(scope, KEY).is_err());
        assert!(p.delete_user(scope, &group).is_err());
        assert!(p.delete_user(scope, &line).is_ok());
        p.hidden.insert((scope, dir.clone()));
        p.delete_user(scope, &dir)?;
        assert!(!p.hidden.contains(&(scope, dir)));
        assert_eq!(p.menu_name(scope, &missing[0]), None);
        p.dissolve_folder(scope, &group)?;
        assert_eq!(p.menu_icon(scope, &group), None);
        assert_eq!(
            p.arrangement(scope, &roots),
            Some(vec![
                MenuNode::Item(app.clone()),
                MenuNode::Item(KEY.into())
            ])
        );
        p.hidden.insert((scope, app.clone()));
        assert_eq!(p.arrangement(scope, &roots), None);
        p.add_user(scope, &roots, None, "", Separator)?;
        p.add_user(
            scope,
            &roots,
            None,
            "应用",
            Application(r"C:\Tool.exe".into()),
        )?;
        p.add_user(scope, &roots, None, "目录", Folder(r"D:\".into()))?;
        let disk = codec::encode(&p)?;
        assert!(disk.starts_with("IconLayer 3\n"));
        assert_eq!(codec::decode(&disk)?, p);
        let catalog = catalog::Catalog::new(p.clone());
        assert!(catalog.popup_rules().is_none());
        let directory = catalog.directory(None, []);
        assert!(directory.unknown.is_empty());
        let tree = tree::Tree::project(&directory, &p, scope, "命令", &Default::default());
        assert!(
            tree.rows()
                .iter()
                .any(|r| r.key == app && r.hidden && r.displayed)
        );
        assert_eq!(p.user_action(scope, &app), Some(&cmd));
    }
    for scope in MenuScope::ALL {
        assert!(p.has_menu_rules(scope));
        p.reset_scope(scope);
        assert!(!p.has_menu_rules(scope));
    }
    assert_eq!(p, defaults);
    Ok(())
}

#[test]
fn invalid_actions_or_inconsistent_records_do_not_replace_a_rule() -> AppResult<()> {
    use MenuScope::File;
    use UserAction::*;
    let mut p = Preferences::default();
    let key = p.add_user(File, &[], None, "测试", Application(r"C:\Tool.exe".into()))?;
    let before = p.clone();
    for action in [
        Separator,
        Application("tool.exe".into()),
        Application(r"C:\Tool.cmd".into()),
        Folder(r"\\server\share".into()),
        Command {
            target: r"C:\Tool.exe".into(),
            args: "a\nb".into(),
        },
    ] {
        assert!(p.edit_user(File, &key, "测试", action).is_err());
    }
    assert!(p.set_menu_style(File, &key, None, None).is_err());
    assert!(p.set_menu_style(File, KEY, Some("a\tb"), None).is_err());
    assert_eq!(p, before);
    let disk = codec::encode(&p)?;
    for bad in [
        disk.replace("IconLayer 3", "IconLayer 2"),
        disk.replace("IconLayer 3", "IconLayer 4"),
        disk.replace("done\n", ""),
        disk.replace("u0001\n", "u0002\n"),
        disk.replace("file u0001", "desktop u0001"),
        disk.replace("u0001", KEY),
        disk.replace("- app", "unknown app"),
        disk.replace("app\t", "other\t"),
        disk.replace("C:\\Tool.exe", "tool.exe"),
        disk.replace("done\n", "file u0001 - separator\t\t\t\ndone\n"),
    ] {
        assert_eq!(codec::decode(&bad), Err(codec::INVALID.into()));
    }
    Ok(())
}
