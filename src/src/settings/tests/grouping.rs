use super::*;
use MenuNode::{Folder, Item};
use MenuScope::{File, Multiple};

fn key(id: usize) -> String {
    format!("k{id:016x}")
}

fn item(id: usize) -> MenuNode {
    Item(key(id))
}

fn folder(id: &str, name: &str, children: Vec<MenuNode>) -> MenuNode {
    Folder {
        key: id.into(),
        name: name.into(),
        children,
    }
}

#[test]
fn edit_preserves_unavailable_items_and_reorders_at_any_level() -> AppResult<()> {
    let mut p = Preferences::default();
    let roots = [key(1), key(2), key(3)];
    let a = p.create_folder(File, &roots, None, " A ")?;
    let b = p.create_folder(File, &roots, Some(&a), "B")?;
    p.move_node(File, &roots, &key(2), Some(&b), None)?;
    p.move_node(File, &roots, &key(3), Some(&a), Some(&b))?;
    p.move_node(File, &roots, &a, None, Some(&key(1)))?;
    p.rename_folder(File, &b, "压缩 & 分享")?;

    // Another object lacks commands 2/3 and introduces command 4.
    let next = [key(4), key(1)];
    let empty = folder(&b, "压缩 & 分享", vec![]);
    assert_eq!(
        p.tree(File, &next),
        [folder(&a, "A", vec![empty]), item(1), item(4)]
    );
    assert_eq!(p.arrangement(File, &next), Some(vec![item(1), item(4)]));
    p.move_node(File, &next, &key(4), Some(&a), Some(&b))?;
    p.dissolve_folder(File, &a)?;
    let all = [key(1), key(2), key(3), key(4), key(4)];
    assert_eq!(
        p.tree(File, &all),
        [
            item(3),
            item(4),
            folder(&b, "压缩 & 分享", vec![item(2)]),
            item(1)
        ]
    );
    p.dissolve_folder(File, &b)?;
    assert_eq!(p.tree(File, &all), [item(3), item(4), item(2), item(1)]);
    assert_eq!(p.arrangement(Multiple, &roots), None);
    Ok(())
}

#[test]
fn mask_is_inherited_but_only_the_users_checks_persist() -> AppResult<()> {
    let session = Session::new(false, true);
    let mut p = session.current();
    let roots = [key(1), key(2)];
    p.menu_organization = true;
    let outer = p.create_folder(File, &roots, None, "工具")?;
    let inner = p.create_folder(File, &roots, Some(&outer), "扫描")?;
    for key in &roots {
        p.move_node(File, &roots, key, Some(&inner), None)?;
    }
    let other = p.create_folder(Multiple, &roots, None, "多选")?;
    p.hidden.extend([
        (File, outer.clone()),
        (File, key(2)),
        (Multiple, other.clone()),
    ]);
    assert!(!organized(File)); // Editing a draft changes no open popup.
    session.commit(p.clone())?;
    assert_eq!(
        catalog::directory(&session.catalog).unknown,
        [(File, key(2))].into()
    );
    session.in_menu(|| {
        assert!(organized(File) && hidden(File, &inner));
        assert!(hidden(File, &key(1)) && hidden(File, &key(2)));
        assert!(!hidden(Multiple, &key(1)));
        assert_eq!(
            arrangement(File, &[key(1), key(2), key(3)]),
            Some(vec![item(3)])
        );
        let another = Session::new(false, true);
        another.in_menu(|| assert!(!organized(File) && !hidden(File, &key(1))));
        assert!(hidden(File, &key(1)));
    });
    assert!(!hidden(File, &key(1)));
    p.hidden.remove(&(File, outer.clone()));
    session.commit(p.clone())?;
    session.in_menu(|| {
        assert!(!hidden(File, &key(1)) && hidden(File, &key(2)));
        let child = folder(&inner, "扫描", vec![item(1)]);
        assert_eq!(
            arrangement(File, &roots),
            Some(vec![folder(&outer, "工具", vec![child])])
        );
        assert_eq!(arrangement(File, &[key(3)]), None);
    });
    p.hidden.insert((File, outer.clone()));
    p.dissolve_folder(File, &outer)?;
    assert!(!p.hidden.contains(&(File, outer)));
    p.hidden.insert((File, inner));
    p.reset_tree(File);
    assert_eq!(p.hidden, [(File, key(2)), (Multiple, other)].into());
    assert!(p.has_tree(Multiple) && !p.has_tree(File));
    p.hidden.clear();
    session.commit(p)?;
    session.in_menu(|| assert!(!hidden(File, &key(2)) && !organized(File)));
    Ok(())
}

fn entry(id: usize, label: &str) -> MenuEntry {
    MenuEntry {
        scope: File,
        key: key(id),
        label: label.into(),
        trail: vec![],
        origin: Default::default(),
    }
}

#[test]
fn collected_path_v1_roundtrip_and_restore() -> AppResult<()> {
    let mut p = Preferences::default();
    let roots = [key(1), key(2)];
    let group = p.create_folder(File, &roots, None, "工具")?;
    let nested = p.create_folder(File, &roots, Some(&group), "常用")?;
    let leaf = MenuEntry {
        origin: MenuOrigin::Leaf(vec![key(1), key(3)]),
        trail: vec!["Archive".into(), "Extract".into()],
        ..entry(4, "private.zip")
    };
    let old = store::encode(&p)?;
    p.move_child(&leaf, Some(&nested), None)?;
    let saved = store::encode(&p)?;
    let line = format!("child {} {} {}", key(1), key(3), key(4));
    assert!(saved.contains(&line));
    assert!(!saved.contains("private") && !saved.contains("Archive"));
    assert_eq!(store::decode(&saved)?, p);
    for malformed in [
        format!("child {}", key(4)),
        format!("child {} 77", key(1)),
        format!("child {} {}", key(4), key(4)),
        format!("{line}\n{line}"),
    ] {
        assert!(store::decode(&saved.replace(&line, &malformed)).is_err());
    }
    let mut restored = p.clone();
    restored.move_child(&leaf, None, None)?;
    assert_eq!(store::encode(&restored)?, old);
    assert_eq!(store::decode(&old)?, restored);
    p.dissolve_folder(File, &nested)?;
    assert!(store::encode(&p)?.contains(&line));
    p.dissolve_folder(File, &group)?;
    assert_eq!(p.tree(File, &roots), [item(1), item(2)]);
    Ok(())
}

#[test]
fn one_click_groups_explicit_products_only_preserving_order_and_hidden_items() -> AppResult<()> {
    let session = Session::new(false, true);
    let entries = [
        entry(1, "使用火绒安全解除占用"),
        entry(2, "使用其他应用"),
        entry(3, "7-Zip 打开压缩包"),
        entry(4, "使用火绒安全粉碎文件"),
        entry(5, "使用 7-zip 添加到压缩包"),
        entry(6, "使用默认应用"),
        entry(7, "打开文件位置"),
        entry(8, "打开方式"),
        entry(9, "复制链接"),
        entry(10, "复制到"),
        entry(11, "火绒安全扫描"),
        entry(12, "WinRAR 解压"),
        MenuEntry {
            scope: Multiple,
            ..entry(13, "WinRAR 添加")
        },
        MenuEntry {
            trail: vec!["打开方式".into()],
            ..entry(14, "WinRAR 打开")
        },
        entry(15, "WinRarity"),
    ];
    session.in_menu(|| observe_menu(&entries));
    let directory = catalog::directory(&session.catalog);
    let roots = directory.roots(File);
    assert_eq!(roots, (1..=12).chain([15]).map(key).collect::<Vec<_>>());

    let mut p = Preferences {
        menu_organization: true,
        ..Default::default()
    };
    let manual = p.create_folder(File, &roots, None, "常用")?;
    p.move_node(File, &roots, &key(11), Some(&manual), None)?;
    p.hidden.insert((File, key(4)));
    assert_eq!(p.auto_group(File, &directory.entries)?, 2);
    let tree = p.tree(File, &roots);
    let huorong = tree[0].key();
    let zip = tree[2].key();
    assert_eq!(
        tree,
        [
            folder(huorong, "火绒", vec![item(1), item(4)]),
            item(2),
            folder(zip, "7-Zip", vec![item(3), item(5)]),
            item(6),
            item(7),
            item(8),
            item(9),
            item(10),
            item(12),
            item(15),
            folder(&manual, "常用", vec![item(11)])
        ]
    );
    let popup = p.arrangement(File, &roots).unwrap();
    assert_eq!(popup[0], folder(huorong, "火绒", vec![item(1)]));
    p.hidden.insert((File, huorong.to_owned()));
    let snapshot = p.clone();
    assert_eq!(p.auto_group(File, &entries)?, 0);
    assert_eq!(p, snapshot);
    let disk = store::encode(&p)?;
    assert!(!disk.contains("解除占用") && !disk.contains("默认应用"));
    session.commit(store::decode(&disk)?)?;
    session.in_menu(|| {
        assert!(hidden(File, &key(1)) && hidden(File, &key(4)));
        assert!(!hidden(File, &key(11)));
        assert_eq!(arrangement(File, &roots).unwrap()[0], item(2));
    });
    Ok(())
}

#[test]
fn failed_edits_leave_the_original_tree_intact() -> AppResult<()> {
    let mut p = Preferences::default();
    let roots = [key(1), key(2)];
    let top = p.create_folder(File, &roots, None, "A")?;
    let mut deep = top.clone();
    for _ in 1..organization::MAX_DEPTH {
        deep = p.create_folder(File, &roots, Some(&deep), "嵌套")?;
    }
    let loose = p.create_folder(File, &roots, None, "B")?;
    let original = p.clone();
    assert!(p.move_node(File, &roots, &top, Some(&deep), None).is_err());
    assert!(p.move_node(File, &roots, &top, Some(&top), None).is_err());
    assert!(
        p.move_node(File, &roots, &loose, Some(&deep), None)
            .is_err()
    );
    assert!(
        p.move_node(File, &roots, &key(1), Some(&key(2)), None)
            .is_err()
    );
    assert!(
        p.move_node(File, &roots, &key(1), None, Some(&deep))
            .is_err()
    );
    assert!(p.move_node(File, &roots, &key(3), None, None).is_err());
    assert!(p.create_folder(File, &roots, Some(&deep), "C").is_err());
    assert!(p.dissolve_folder(File, &key(1)).is_err());
    for name in [" ", "a\nb", r"C:\Users\private", "a/b", &"🎁".repeat(25)] {
        assert!(p.rename_folder(File, &top, name).is_err());
    }
    assert_eq!(p, original);
    p.move_node(File, &roots, &key(1), Some(&deep), None)?;
    assert_eq!(store::decode(&store::encode(&p)?)?, p);
    Ok(())
}

#[test]
fn reject_malformed_tree_and_non_opaque_keys_on_read_and_write() -> AppResult<()> {
    let header = store::encode(&Preferences::default())?;
    let nested: String = (0..=organization::MAX_DEPTH)
        .map(|i| format!("g{i:04x} A\n"))
        .collect();
    let many: String = (0..=organization::MAX_FOLDERS)
        .map(|i| format!("g{i:04x} A\nend\n"))
        .collect();
    for corrupt in [
        "menu file\nend\n".to_owned(),
        "menu file\ng0001 A\nend\n".to_owned(),
        "menu file\ng0001 A\ng0001 B\nend\nend\nend\n".to_owned(),
        "menu file\ng0001  A\nend\nend\n".to_owned(),
        "menu file\nC:\\private.txt\nend\n".to_owned(),
        "menu file\ng0001 C:\\private.txt\nend\nend\n".to_owned(),
        "hide multiple g0001\nmenu file\ng0001 A\nend\nend\n".to_owned(),
        format!("menu file\n{KEY}\ng0001 A\n{KEY}\nend\nend\n"),
        format!("menu file\n{KEY}\nend\nmenu file\n{KEY}\nend\n"),
        format!(
            "menu file\n{nested}{}",
            "end\n".repeat(organization::MAX_DEPTH + 2)
        ),
        format!("menu file\n{many}end\n"),
        "a".repeat(256 * 1024),
    ] {
        assert!(store::decode(&format!("{header}{corrupt}")).is_err());
    }
    let mut p = Preferences::default();
    p.create_folder(File, &["arbitrary caption".into()], None, "A")?;
    assert!(store::encode(&p).is_err());
    p.reset_tree(File);
    p.hidden.insert((File, "g0001".into()));
    assert!(store::encode(&p).is_err());
    Ok(())
}

#[test]
fn reopen_an_old_file_without_leaking_the_catalog_or_overwriting_a_newer_layout() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("settings-tree")?;
    let dir = root.join("IconLayer");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("settings.txt");
    let old = format!(
        "IconLayer 1\nmode night\nsize small\nbadges false\ncheckboxes true\nlabels light\nhide file {KEY}\n"
    );
    let legacy = old.replace("hide file", "material acrylic\ndesign liquid\nhide file");
    fs::write(&path, &legacy).unwrap();
    let open = || Session::fixture(root.clone());
    let session = open();
    let stale = open();
    let mut p = session.current();
    assert_eq!(p.mode, Mode::Custom);
    assert_eq!(fs::read_to_string(&path).unwrap(), legacy);
    let entry = entry(1, "打开 private.txt");
    session.in_menu(|| observe_menu(&[entry]));
    let roots = [key(1), KEY.into()];
    let group = p.create_folder(File, &roots, None, "日常 🎁 & 工具")?;
    p.move_node(File, &roots, &key(1), Some(&group), None)?;
    p.hidden.insert((File, group));
    session.commit(p.clone())?;
    let disk = fs::read_to_string(&path).unwrap();
    assert!(!disk.contains("material ") && !disk.contains("design "));
    assert!(!disk.contains("private") && !disk.contains("打开"));
    let mut stale_p = stale.current();
    stale_p.create_folder(File, &roots, None, "竞争")?;
    assert!(stale.commit(stale_p).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), disk);
    let reopened = open();
    assert_eq!(reopened.current(), p);
    reopened.in_menu(|| assert!(hidden(File, &key(1))));
    p.reset_tree(File);
    reopened.commit(p)?;
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        old.replace("IconLayer 1", "IconLayer 2")
            .replace("size small", "popup custom on\nsize small")
    );
    assert_eq!(
        fs::read_to_string(dir.join("settings-v1.txt")).unwrap(),
        legacy
    );
    println!(
        "{} legacy → grouped → original layout; stale save rejected",
        crate::fixture::evidence(&path)
    );
    Ok(())
}
