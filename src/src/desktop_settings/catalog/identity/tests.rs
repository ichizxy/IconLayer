use super::*;
use crate::{
    Preferences,
    catalog::{Catalog, MenuVisit},
};

// Golden values captured from the pre-extraction visibility::key / history_keys.
#[test]
fn existing_history_and_standard_namespaces_are_byte_stable() {
    let history = history_keys();
    assert_eq!(
        history.each_ref().map(|(old, file, layout)| (
            old.as_str(),
            file.as_str(),
            layout.as_str()
        )),
        [
            (
                "kf47f7a2a47095ca1",
                "k1bcf2552a6c59315",
                "k5faa1cea239e4161"
            ),
            (
                "k0e6dbc5e7401a183",
                "k29918a40dd108b7f",
                "k79985f1e50968643"
            ),
        ]
    );
    let layout = layout_entry("undo", "撤销布局(&Z)\tCtrl+Z");
    assert_eq!(layout.key, history[0].2);
    assert_eq!(layout.label, "撤销布局");
    assert_eq!(layout.trail, ["桌面管理"]);
    assert_eq!(layout.origin, MenuOrigin::Management);
    assert_eq!(
        standard(MenuScope::File, file_verb("copy"), "").key,
        "k6f8487bc46eaad2e"
    );
    assert_eq!(key("", "leaf:a & b", 10), "k1d65e8a708bff7af");
}

#[derive(Clone, Copy)]
struct Sample {
    slot: u8,
    row: Row<'static>,
    prohibited: bool,
    reserved: bool,
}

impl Item for Sample {
    type Slot = u8;

    fn row(&self) -> Row<'_> {
        self.row
    }
    fn slot(&self) -> Self::Slot {
        self.slot
    }
    fn matches_slot(&self, saved: &Self::Slot) -> bool {
        self.slot == *saved
    }
    fn prohibited(&self) -> bool {
        self.prohibited
    }
    fn reserved(&self) -> bool {
        self.reserved
    }
}

fn sample(slot: u8, caption: &'static str, verb: &'static str) -> Sample {
    Sample {
        slot,
        row: Row {
            caption,
            verb: Some(verb),
            kind: Kind::Leaf,
            ansi: false,
            special: false,
            empty_bin: false,
        },
        prohibited: false,
        reserved: false,
    }
}

const SCOPE: MenuScope = MenuScope::File;

fn identify(catalog: &mut Catalog, path: &Path, rows: &[Sample]) -> Vec<Option<MenuEntry>> {
    describe(
        SCOPE,
        path,
        rows,
        None,
        |scope, old, new| catalog.migrate_key(scope, old, new),
        |_| panic!("no native filtering"),
    )
}

#[test]
fn ansi_parent_migrates_both_ansi_and_wide_children_on_their_original_path() {
    let mut catalog = Catalog::new(Preferences {
        hidden: [
            "k18633e55002de76e",
            "kc6beae2cb342ed58",
            "k8ae7ebf5385d9e7e",
        ]
        .map(|k| (SCOPE, k.into()))
        .into(),
        ..Default::default()
    });
    let mut group = sample(1, "工具(&T)", "vendor.tools");
    group.row.kind = Kind::Group;
    group.row.ansi = true;
    let root = Path::default();
    let parent = identify(&mut catalog, &root, &[group])
        .pop()
        .unwrap()
        .unwrap();
    assert_eq!(
        parent.origin,
        MenuOrigin::Branch(Some("k18633e55002de76e".into()))
    );
    assert!(catalog.hidden(SCOPE, &parent.key));
    let path = root.child(&parent);
    let mut ansi = sample(2, "搜索工具", "vendor.search-2");
    ansi.row.ansi = true;
    let wide = sample(3, "其他", "vendor.wide");
    let children = identify(&mut catalog, &path, &[ansi, wide]);
    assert_eq!(
        catalog.current().hidden,
        [
            "kc5e5a8929ece5010",
            "k97f5856d45904d23",
            "k2c3cfe1c11726d1f"
        ]
        .map(|k| (SCOPE, k.into()))
        .into()
    );
    for entry in children.into_iter().map(Option::unwrap) {
        assert_eq!(entry.trail, ["工具"]);
        assert_eq!(entry.origin, MenuOrigin::Leaf(path.keys.clone()));
        assert!(catalog.hidden(SCOPE, &entry.key));
    }
}

#[test]
fn ansi_migration_respects_aliases_special_rows_and_previously_observed_keys() {
    let old = "k23340747cb1a9228";
    let new = "k8e2ac010f12fdbd6";
    let mut search = sample(1, "&搜索工具", "vendor.search-2");
    search.row.ansi = true;
    let mut special = search;
    special.row.special = true;
    let mut denied = search;
    denied.prohibited = true;
    let alias = sample(2, "", "vendor.search-2");
    let mut separator = alias;
    separator.row.kind = Kind::Separator;
    let caption_alias = sample(2, "搜索工具(&S)", "vendor.other");
    let mut reserved = search;
    reserved.reserved = true;
    for (rows, observed, migrates) in [
        (vec![search, alias], false, false),
        (vec![search, caption_alias], false, false),
        (vec![search, search], false, false),
        (vec![denied], false, false),
        (vec![special], false, false),
        (vec![search], true, false),
        (vec![search, separator], false, true),
        (vec![reserved], false, true),
    ] {
        let mut catalog = Catalog::new(Preferences {
            hidden: [(SCOPE, old.into())].into(),
            ..Default::default()
        });
        if observed {
            catalog.observe(
                &[standard(SCOPE, "leaf:搜索工具", "搜索工具")],
                &mut MenuVisit::default(),
            );
        }
        let entries = identify(&mut catalog, &Path::default(), &rows);
        let entry = entries[0].as_ref().unwrap();
        assert_eq!(entry.key.trim_start_matches('~'), new);
        assert_eq!(
            entry.persistent(),
            !rows[0].row.special
                && rows
                    .iter()
                    .filter(
                        |item| item.row.kind != Kind::Separator && item.row.verb == search.row.verb
                    )
                    .count()
                    == 1
        );
        assert_eq!(catalog.hidden(SCOPE, old), !migrates);
        assert_eq!(catalog.hidden(SCOPE, new), migrates);
    }
}

#[test]
fn surviving_ordinals_require_the_exact_remaining_sibling_sequence() {
    let parent = MenuEntry {
        origin: MenuOrigin::Branch(None),
        ..standard(SCOPE, "vendor.tools", "工具")
    };
    let path = Path::default().child(&parent);
    let mut previous = Survivors::default();
    let mut visit = |rows: &[Sample], hide: &str| {
        describe(
            SCOPE,
            &path,
            rows,
            Some(&mut previous),
            |_, _, _| panic!("ambiguous siblings must not migrate"),
            |entry| entry.label == hide,
        )
        .into_iter()
        .map(Option::unwrap)
        .collect::<Vec<_>>()
    };
    let [a, b, c] = [1, 2, 3].map(|slot| sample(slot, "搜索", "vendor.search"));
    let all = visit(&[a, b, c], "搜索");
    assert_eq!(visit(&[b, c], "搜索 (2)"), all[1..]);
    assert_eq!(visit(&[c], ""), all[2..]);
    assert_eq!(all[2].origin, MenuOrigin::Fixed);

    // A replacement at the same visible position starts a new ordinal set.
    let fresh = visit(&[a], "");
    assert_ne!(fresh[0].key, all[0].key);
    assert!(fresh[0].persistent() && !all[0].persistent());
    assert_eq!(fresh[0].origin, MenuOrigin::Leaf(path.keys.clone()));
    visit(&[a, b, c], "搜索");
    assert_eq!(visit(&[c, b], ""), all[..2]);
    visit(&[a, b, c], "搜索");
    assert_eq!(visit(&[b], "")[0].key, fresh[0].key);

    // Removing only the last alias leaves no ordinal gap, but slot a
    // still belongs to an ambiguous verb on every subsequent expansion.
    let pair = visit(&[a, b], "搜索 (2)");
    assert_eq!(pair[0].origin, MenuOrigin::Fixed);
    assert_eq!(visit(&[a], ""), pair[..1]);
    assert_eq!(visit(&[a], ""), pair[..1]);
    assert_eq!(visit(&[c], ""), fresh);

    // A provider that removed its own alias was never filtered.
    visit(&[a, b], "");
    assert_eq!(visit(&[a], ""), fresh);
}

#[test]
fn repeated_verb_does_not_consume_the_singletons_rules_or_enter_the_editor() {
    let mut catalog = Catalog::new(Preferences::default());
    let root = Path::default();
    let item = sample(1, "扩展", "vendor.tools");
    let mut alias = sample(2, "另一个", "vendor.tools");
    let single = identify(&mut catalog, &root, &[item])[0].clone().unwrap();
    let mut prefs = Preferences::default();
    prefs
        .set_menu_style(
            SCOPE,
            &single.key,
            Some("常用"),
            Some(crate::MenuIcon::Tool),
        )
        .unwrap();
    prefs.hidden.insert((SCOPE, single.key.clone()));
    let folder = prefs
        .create_folder(SCOPE, std::slice::from_ref(&single.key), None, "组")
        .unwrap();
    prefs
        .move_node(
            SCOPE,
            std::slice::from_ref(&single.key),
            &single.key,
            Some(&folder),
            None,
        )
        .unwrap();
    catalog.apply(prefs.clone());
    let mut visit = MenuVisit::default();
    for caption in ["另一个", ""] {
        alias.row.caption = caption;
        let duplicate = identify(&mut catalog, &root, &[item, alias])
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        for entry in &duplicate {
            assert!(!entry.persistent());
            assert!(!catalog.hidden(SCOPE, &entry.key));
            assert_eq!(prefs.menu_name(SCOPE, &entry.key), None);
            assert_eq!(prefs.menu_icon(SCOPE, &entry.key), None);
        }
        catalog.observe(&duplicate, &mut visit);
        let directory = catalog.directory(None, []);
        assert!(directory.roots(SCOPE).is_empty());
        assert_eq!(prefs.arrangement(SCOPE, &[]), None);
    }
    assert_eq!(catalog.current(), &prefs);
    let again = identify(&mut catalog, &root, &[item])[0].clone().unwrap();
    assert_eq!(again, single);
    assert!(catalog.hidden(SCOPE, &again.key));
    assert_eq!(prefs.menu_name(SCOPE, &again.key), Some("常用"));
    catalog.observe(&[again], &mut visit);
    assert_eq!(catalog.directory(None, []).roots(SCOPE), [single.key]);
}

#[test]
fn same_caption_without_provider_identity_cannot_pass_preferences_to_a_new_branch() {
    let mut catalog = Catalog::new(Preferences::default());
    let mut visit = MenuVisit::default();
    let root = Path::default();
    let mut group = sample(1, "工具", "vendor.group");
    group.row.kind = Kind::Group;
    group.row.verb = None;
    let previous = key("", "group:工具", 0);
    let mut prefs = Preferences::default();
    prefs.hidden.insert((SCOPE, previous.clone()));
    prefs
        .hidden
        .insert((SCOPE, key(&previous, "vendor.action", 0)));
    catalog.apply(prefs.clone());
    for slot in [1, 2] {
        group.slot = slot;
        let entry = identify(&mut catalog, &root, &[group])[0].clone().unwrap();
        let child = identify(
            &mut catalog,
            &root.child(&entry),
            &[sample(3, "命令", "vendor.action")],
        )[0]
        .clone()
        .unwrap();
        for row in [&entry, &child] {
            assert!(!row.persistent());
            assert_eq!(row.origin, MenuOrigin::Fixed);
            assert!(!catalog.hidden(SCOPE, &row.key));
        }
        catalog.observe(&[entry, child], &mut visit);
    }
    assert!(catalog.directory(None, []).entries.is_empty());
    assert_eq!(catalog.current(), &prefs);
}

#[test]
fn observed_anonymous_branch_blocks_later_ansi_alias_and_unopened_descendants() {
    let old = key("", "group:工具", 0);
    let child = key(&old, "vendor.action", 0);
    for enabled in [false, true] {
        let mut prefs = Preferences {
            menu_organization: enabled,
            ..Default::default()
        };
        prefs.hidden.insert((SCOPE, old.clone()));
        prefs.hidden.insert((SCOPE, child.clone()));
        let disk = crate::codec::encode(&prefs).unwrap();
        assert!(disk.starts_with("IconLayer 2\n"));
        let mut catalog = Catalog::new(crate::codec::decode(&disk).unwrap());
        let mut a = sample(1, "工具", "vendor.a");
        a.row.kind = Kind::Group;
        a.row.verb = None;
        let root = Path::default();
        {
            let mut first = MenuVisit::default();
            first.begin(SCOPE);
            let entry = identify(&mut catalog, &root, &[a])[0].clone().unwrap();
            catalog.observe(&[entry], &mut first);
            assert!(catalog.directory(Some(&first), []).entries.is_empty());
        }
        let mut second = MenuVisit::default();
        second.begin(SCOPE);
        let mut b = sample(2, "工具", "vendor.b");
        b.row.kind = Kind::Group;
        b.row.ansi = true;
        let mut popup = catalog.popup_rules();
        let mut view = |path: &Path, item: Sample| {
            let entry = describe(
                SCOPE,
                path,
                &[item],
                None,
                |scope, old, new| catalog.migrate_popup(scope, old, new, popup.as_mut()),
                |_| panic!("no filtering"),
            )[0]
            .clone()
            .unwrap();
            assert!(entry.persistent());
            assert!(!catalog.hidden(SCOPE, &entry.key));
            assert!(!popup.as_ref().is_some_and(|p| p.hidden(SCOPE, &entry.key)));
            catalog.observe(std::slice::from_ref(&entry), &mut second);
            entry
        };
        let parent = view(&root, b);
        assert_eq!(parent.origin, MenuOrigin::Branch(None));
        view(&root.child(&parent), sample(3, "命令", "vendor.action"));
        assert_eq!(catalog.current(), &prefs);
        assert_eq!(catalog.directory(Some(&second), []).unknown, prefs.hidden);
    }
}
