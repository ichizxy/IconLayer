mod rules;

// Provider identity is not available for every extension. Match only
// explicit product names in action captions; never save a caption fragment.
pub(super) fn product(caption: &str) -> Option<&'static str> {
    let text = caption.trim().to_ascii_lowercase();
    let head = rules::PREFIXES
        .iter()
        .copied()
        .find_map(|p| text.strip_prefix(p))
        .unwrap_or(&text)
        .trim_start();
    rules::PRODUCTS.iter().copied().find(|name| {
        head.split_at_checked(name.len())
            .is_some_and(|(prefix, tail)| {
                prefix.eq_ignore_ascii_case(name)
                    && !tail.starts_with(|c: char| c.is_ascii_alphanumeric())
            })
    })
}

#[test]
fn grouping_needs_a_product_at_the_start_or_after_one_explicit_action() {
    for &name in rules::PRODUCTS {
        assert_eq!(product(name), Some(name));
        assert_eq!(
            product(&format!("  {} 工具", name.to_ascii_uppercase())),
            Some(name)
        );
        for suffix in ["x", "7"] {
            assert_eq!(product(&format!("{name}{suffix}")), None, "{name}");
        }
    }
    for &prefix in rules::PREFIXES {
        let action = format!("\t{}  GiT Bash", prefix.to_ascii_uppercase());
        assert_eq!(product(&action), Some("Git"), "{action}");
    }
    for (caption, expected) in [
        ("使用火绒安全粉碎文件", "火绒"),
        ("通过 7-zip 添加", "7-Zip"),
        ("OPEN WITH Visual Studio Code", "Visual Studio Code"),
        ("scan with Microsoft defender", "Microsoft Defender"),
        ("edit with notepad++", "Notepad++"),
        ("分享到微信", "微信"),
        ("Git-工具", "Git"),
    ] {
        assert_eq!(product(caption), Some(expected), "{caption}");
    }
    for unknown in [
        "",
        "GitHub",
        "WinRarity",
        "360",
        "添加到压缩包",
        "Git2",
        "我的 OneDrive",
        "Open WithGit",
        "使用打开Git",
        "工具 (WPS Office)",
    ] {
        assert_eq!(product(unknown), None, "{unknown}");
    }
}

#[test]
fn namesakes_and_manual_placements_are_not_auto_group_targets() -> super::AppResult<()> {
    use super::{MenuEntry, MenuNode, MenuScope::File, Preferences, codec};
    let entries = [
        "Git Bash",
        "Git GUI",
        "Git 新建",
        "WinRAR 添加",
        "WINRAR 解压",
    ]
    .into_iter()
    .enumerate()
    .map(|(id, label)| MenuEntry {
        scope: File,
        key: format!("k{id:016x}"),
        label: label.into(),
        trail: vec![],
        origin: Default::default(),
    })
    .collect::<Vec<_>>();
    let roots = entries.iter().map(|e| e.key.clone()).collect::<Vec<_>>();
    let mut p = Preferences::default();
    let manual = p.create_folder(File, &roots, None, "winrar")?;
    p.move_node(File, &roots, &roots[2], Some(&manual), None)?;
    assert_eq!(p.auto_group(File, &entries)?, 1);
    let tree = p.tree(File, &roots);
    assert!(matches!(&tree[0], MenuNode::Folder { name, children, .. }
        if name == "Git" && children.iter().map(MenuNode::key).eq(roots[..2].iter().map(String::as_str))));
    assert!(matches!(&tree[3], MenuNode::Folder { key, children, .. }
        if key == &manual && children == &[MenuNode::Item(roots[2].clone())]));
    let disk = codec::encode(&p)?;
    assert!(!disk.contains("解压") && !disk.contains("GUI"));
    assert_eq!(p.auto_group(File, &entries)?, 0);
    assert_eq!(codec::decode(&disk)?, p);
    Ok(())
}
