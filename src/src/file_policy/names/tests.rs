use super::*;
use alloc::vec::Vec;

#[test]
fn selection_and_limit_count_utf16_units_not_characters() {
    let edit = Edit::new("📁.a.📄", "📁.a", "📁.a", false);
    assert_eq!((edit.visible, edit.hidden), ("📁.a", ".📄"));
    assert_eq!((edit.selection, edit.limit()), (4, 252));
    let input = |s: &str| edit.finish(&s.encode_utf16().collect::<Vec<_>>());
    assert_eq!(input("").unwrap(), None);
    assert_eq!(input(edit.visible).unwrap().as_deref(), Some("📁.a.📄"));
    assert_eq!(input("改.名").unwrap().as_deref(), Some("改.名.📄"));
    assert!(edit.finish(&[0xd83d]).is_err());
    assert!(edit.finish(&[0xdc00]).is_err());
    assert!(valid_name(&input(&"📁".repeat(126)).unwrap().unwrap()));
    assert!(!valid_name(&input(&"📁".repeat(127)).unwrap().unwrap()));
}

#[test]
fn aliases_are_not_hidden_extensions_and_folders_have_no_suffix() {
    let alias = Edit::new("abc.tar.gz", "abc.tar", "abc", false);
    assert_eq!((alias.visible, alias.selection), ("abc.tar.gz", 7));
    let shortcut = Edit::new("abc.tar.LnK", "abc.tar", "target", false);
    assert_eq!((shortcut.visible, shortcut.hidden), ("abc.tar", ".LnK"));
    let folder = Edit::new("abc.LnK", "abc", "abc", true);
    assert_eq!(
        (folder.visible, folder.hidden, folder.selection),
        ("abc.LnK", "", 7)
    );
}

#[test]
fn compare_extensions_only_when_the_old_leaf_has_one() {
    assert!(!extension_changed(None, Some("txt")));
    assert!(!extension_changed(Some("Ü"), Some("ü")));
    assert!(extension_changed(Some("txt"), Some("md")));
    assert!(extension_changed(Some("txt"), None));
}

#[test]
fn reject_paths_controls_and_device_stems_even_with_extensions() {
    for bad in [
        "",
        ".",
        "..",
        "file.",
        "file ",
        "a\0b",
        "a\nb",
        "a:b",
        "a/b",
        r"a\b",
        "con",
        "PrN.TXT",
        "Aux  .a.b",
        "nul",
        "conin$.txt",
        "conout$",
        "COM0",
        "com¹.log",
        "LPT²",
        "lpt³.md",
        "LPT9",
    ] {
        assert!(!valid_name(bad), "{bad:?}");
    }
    for good in [".gitignore", "COM10", "com¹a.txt", "auxiliary", "项目.📄"] {
        assert!(valid_name(good), "{good:?}");
    }
}

#[test]
fn conflicts_skip_the_first_name_but_copies_and_links_do_not() {
    use PasteSuffix::*;
    let copy = Action {
        effect: Effect::Copy,
        name: Name::Generated,
    };
    let conflict = Action {
        name: Name::Conflict,
        ..copy
    };
    let link = Action {
        effect: Effect::Link,
        ..copy
    };
    assert_eq!(
        paste_suffix(conflict, false, 1),
        BeforeExtension(" (2)".into())
    );
    assert_eq!(paste_suffix(conflict, true, 2), AfterLeaf(" (3)".into()));
    assert_eq!(
        paste_suffix(copy, false, 1),
        BeforeExtension(" - 副本".into())
    );
    assert_eq!(paste_suffix(copy, true, 2), AfterLeaf(" - 副本 (2)".into()));
    assert_eq!(
        paste_suffix(link, false, 1),
        AfterLeaf(" - 快捷方式.lnk".into())
    );
    assert_eq!(
        paste_suffix(link, true, 2),
        AfterLeaf(" - 快捷方式 (2).lnk".into())
    );
    assert_eq!(created("文件夹", None, 1), "新建文件夹");
    assert_eq!(created("文本文档", Some("md"), 2), "新建文本文档 (2).md");
}
