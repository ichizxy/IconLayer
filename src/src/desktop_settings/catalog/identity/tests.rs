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
        assert_eq!(entries[0].as_ref().unwrap().key, new);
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
    assert_eq!(fresh[0].key, all[0].key);
    assert_eq!(fresh[0].origin, MenuOrigin::Leaf(path.keys.clone()));
    visit(&[a, b, c], "搜索");
    assert_eq!(visit(&[c, b], ""), all[..2]);
    visit(&[a, b, c], "搜索");
    assert_eq!(visit(&[b], "")[0].key, all[0].key);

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
