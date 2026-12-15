use super::*;
use MenuScope::{File, Folder};

fn entry(key: &str, label: &str, trail: &[&str], origin: MenuOrigin) -> MenuEntry {
    MenuEntry {
        scope: Folder,
        key: key.into(),
        label: label.into(),
        trail: trail.iter().map(|s| s.to_string()).collect(),
        origin,
    }
}

fn directory() -> Directory {
    use MenuOrigin::*;
    Directory {
        initial: Some(Folder),
        observed: [Folder].into(),
        unknown: [(Folder, "missing".into()), (File, "other".into())].into(),
        entries: vec![
            entry("open", "Open", &[], Fixed),
            entry("provider", "Tools", &[], Branch(None)),
            entry("formats", "Formats", &["Tools"], Branch(None)),
            entry("search", "Search", &[], Fixed),
            entry("fixed", "More", &["Tools"], Fixed),
            entry(
                "extract",
                "Extract",
                &["Tools", "Formats"],
                Leaf(vec!["provider".into(), "formats".into()]),
            ),
            entry("manage", "Undo", &["Manage"], Management),
            entry("orphan", "Lost", &["Absent", "Path"], Fixed),
            MenuEntry {
                scope: File,
                ..entry("open", "Other", &[], Fixed)
            },
        ],
    }
}

fn index(tree: &Tree, key: &str) -> usize {
    tree.rows().iter().position(|r| r.key == key).unwrap()
}

fn view(d: &Directory, prefs: &Preferences, query: &str) -> Tree {
    Tree::project(d, prefs, Folder, query, &BTreeMap::new())
}

#[test]
fn search_preserves_paths_excludes_siblings_and_keeps_unknowns_scoped() {
    let d = directory();
    let mut prefs = Preferences::default();
    let roots = d.roots(Folder);
    let group = prefs.create_folder(Folder, &roots, None, "Custom").unwrap();
    prefs
        .move_node(Folder, &roots, "provider", Some(&group), None)
        .unwrap();
    prefs.hidden = d.unknown.clone();

    let tree = view(&d, &prefs, " EXtrAct ");
    let shown: Vec<_> = tree
        .rows()
        .iter()
        .filter(|r| r.displayed)
        .map(|r| r.key.as_str())
        .collect();
    assert_eq!(shown, [group.as_str(), "provider", "formats", "extract"]);
    for pair in shown.windows(2) {
        assert_eq!(
            tree.rows()[index(&tree, pair[1])].parent,
            Some(index(&tree, pair[0]))
        );
    }
    assert!(
        tree.rows()
            .iter()
            .filter(|r| r.displayed)
            .all(|r| r.expanded)
    );
    assert_eq!(
        tree.notice,
        Some(Notice {
            scope: Folder,
            unknown: 1,
            empty: false
        })
    );
    assert_eq!(tree.rows()[index(&tree, "open")].label, "Open");
    let orphan = &tree.rows()[index(&tree, "orphan")];
    assert_eq!(orphan.label, "Absent  ›  Path  ›  Lost");
    assert_eq!(orphan.parent, None);
    assert_eq!(orphan.kind, Kind::NativeChild);
    let managed = &tree.rows()[index(&tree, "manage")];
    assert_eq!(managed.label, "Manage  ›  Undo");
    assert_eq!(managed.parent, None);
    assert_eq!(managed.kind, Kind::Management);

    let branch = view(&d, &prefs, "tools");
    assert!(branch.rows()[index(&branch, "fixed")].displayed);
    assert!(branch.rows()[index(&branch, "extract")].displayed);
    assert!(view(&d, &prefs, "other").notice.unwrap().empty);
}

#[test]
fn parent_masks_preserve_explicit_preferences_even_across_filtered_rows() {
    let d = directory();
    let prefs = Preferences {
        hidden: [(Folder, "extract".into()), (File, "provider".into())].into(),
        ..Preferences::default()
    };
    let mut t = view(&d, &prefs, "extract");
    let root = index(&t, "provider");
    let branch = index(&t, "formats");
    let sibling = index(&t, "fixed");
    let leaf = index(&t, "extract");
    assert!(t.rows()[root].checked());
    assert!(!t.rows()[leaf].checked());
    assert!(!t.rows()[leaf].masked);
    assert_eq!(t.set_hidden(root, true), [branch, leaf]);
    assert!(t.rows()[sibling].masked);
    assert!(t.set_hidden(leaf, false).is_empty());
    assert!(t.rows()[leaf].hidden);
    assert_eq!(t.set_hidden(root, false), [branch, leaf]);
    assert!(!t.rows()[leaf].checked());
    assert!(t.rows()[sibling].checked());
    assert_eq!(t.set_hidden(branch, true), [leaf]);
    assert_eq!(t.set_hidden(root, true), [branch]);
    assert_eq!(t.set_hidden(root, false), [branch]);
    assert!(t.rows()[leaf].masked);
}

#[test]
fn picker_and_drag_share_origin_and_require_the_observed_ancestor_keys() {
    let mut d = directory();
    let mut prefs = Preferences::default();
    let group = prefs
        .create_folder(Folder, &d.roots(Folder), None, "Formats")
        .unwrap();
    // The sibling after this folder is not a root anchor for a returning leaf.
    prefs
        .move_node(Folder, &d.roots(Folder), "search", None, None)
        .unwrap();
    let t = view(&d, &prefs, "");
    let leaf = index(&t, "extract");
    let folder = index(&t, &group);
    assert_eq!(t.rows()[leaf].kind, Kind::NativeLeaf);
    assert_eq!(t.step(leaf, Step::Out), None);
    assert!(
        t.plan_move(
            leaf,
            Destination {
                parent: None,
                before: None
            }
        )
        .is_none()
    );
    assert!(t.can_choose_destination(leaf));
    assert_eq!(t.destinations(leaf).next(), Some((Target::Origin, None)));
    assert!(t.drop_at_end(leaf).is_none());
    assert!(t.drop_on(leaf, folder, 1, 0..40).is_none());
    assert!(t.drop_on(leaf, index(&t, "open"), 20, 0..40).is_none());
    let dest = t.drop_on(leaf, folder, 20, 0..40).unwrap().dest;
    assert_eq!(t.destinations(leaf).nth(1).unwrap().1, Some(dest));
    let plan = t.plan_move(leaf, dest).unwrap();
    assert!(plan.leaf);
    assert_eq!(plan.parent.as_deref(), Some(group.as_str()));
    let entry = d.entries.iter_mut().find(|e| e.key == plan.source).unwrap();
    prefs
        .move_child(entry, plan.parent.as_deref(), plan.before.as_deref())
        .unwrap();

    let t = view(&d, &prefs, "");
    let leaf = index(&t, "extract");
    assert_eq!(t.rows().iter().filter(|r| r.key == "extract").count(), 1);
    assert_eq!(t.rows()[leaf].kind, Kind::Collected);
    assert_eq!(t.rows()[leaf].parent, Some(index(&t, &group)));
    assert_eq!(t.destinations(leaf).nth(1).unwrap().1, None);
    let origin = index(&t, "formats");
    assert!(t.rows()[origin].kind.fixed());
    let back = t.drop_on(leaf, origin, 1, 0..40).unwrap();
    assert_eq!(back.mark, DropMark::Into);
    assert_eq!(
        t.destinations(leaf).next(),
        Some((Target::Origin, Some(back.dest)))
    );
    assert_eq!(t.step(leaf, Step::Out), Some(back.dest));
    assert_eq!(t.plan_move(leaf, back.dest).unwrap().parent, None);
    assert!(t.drop_on(leaf, index(&t, "fixed"), 20, 0..40).is_none());

    // Same leaf key and last parent, but no longer the exact provider path.
    let entry = d.entries.iter_mut().find(|e| e.key == "extract").unwrap();
    entry.origin = MenuOrigin::Leaf(vec!["new-root".into(), "formats".into()]);
    let changed = view(&d, &prefs, "");
    let leaf = &changed.rows()[index(&changed, "extract")];
    assert_eq!(leaf.kind, Kind::NativeLeaf);
    assert_eq!(leaf.parent, Some(index(&changed, "formats")));
    d.entries.retain(|e| e.key != "formats");
    let orphaned = view(&d, &prefs, "");
    let leaf = &orphaned.rows()[index(&orphaned, "extract")];
    assert_eq!(leaf.parent, None);
    assert_eq!(leaf.label, "Tools  ›  Formats  ›  Extract");
}

#[test]
fn shortcuts_and_insertion_lines_resolve_the_same_unfiltered_order() {
    let d = directory();
    let mut prefs = Preferences::default();
    let roots = d.roots(Folder);
    let group = prefs.create_folder(Folder, &roots, None, "New").unwrap();
    let subgroup = prefs
        .create_folder(Folder, &roots, Some(&group), "New (2)")
        .unwrap();
    let expanded = [(group.clone(), false), ("provider".into(), true)].into();
    let t = Tree::project(&d, &prefs, Folder, "", &expanded);
    let open = index(&t, "open");
    let provider = index(&t, "provider");
    let search = index(&t, "search");
    let folder = index(&t, &group);
    let child = index(&t, &subgroup);
    assert!(t.rows()[provider].expanded);
    assert!(!t.rows()[folder].expanded);
    assert!(t.rows()[child].expanded);
    assert_eq!(t.new_folder_name("New"), "New (3)");
    assert_eq!(t.first_child(folder), Some(subgroup.as_str()));
    assert_eq!(
        t.destinations(folder).collect::<Vec<_>>(),
        [(Target::Root, None)]
    );
    assert!(!t.can_choose_destination(folder));
    assert!(t.drop_on(folder, child, 20, 0..40).is_none());
    assert!(t.drop_on(folder, folder, 1, 0..40).is_none());
    for (y, mark) in [
        (9, DropMark::Before),
        (10, DropMark::Into),
        (29, DropMark::Into),
        (30, DropMark::After),
    ] {
        assert_eq!(t.drop_on(open, folder, y, 0..40).unwrap().mark, mark);
    }
    assert_eq!(t.drop_at_end(open), t.drop_on(open, folder, 39, 0..40));
    let downward = t.step(open, Step::Down).unwrap();
    assert_eq!(downward, t.drop_on(open, provider, 20, 0..40).unwrap().dest);
    assert_eq!(downward.before, Some(search));
    let upward = t.step(search, Step::Up).unwrap();
    assert_eq!(upward, t.drop_on(search, provider, 19, 0..40).unwrap().dest);
    let unchanged = t.drop_on(open, provider, 1, 0..40).unwrap().dest;
    assert!(t.plan_move(open, unchanged).is_none());
    assert!(
        t.plan_move(
            folder,
            Destination {
                parent: Some(child),
                before: None
            }
        )
        .is_none()
    );
    for key in ["fixed", "formats", "manage", "orphan"] {
        let fixed = index(&t, key);
        assert!(!t.can_choose_destination(fixed));
        assert!(t.step(fixed, Step::Up).is_none());
        assert!(t.drop_on(fixed, folder, 20, 0..40).is_none());
        assert!(t.drop_on(open, fixed, 20, 0..40).is_none());
        assert!(t.plan_move(fixed, upward).is_none());
    }

    let filtered = view(&d, &prefs, "open");
    assert_eq!(filtered.step(open, Step::Down), Some(downward));
    assert_eq!(filtered.drop_at_end(open).unwrap().row, open);
    assert!(filtered.drop_on(open, folder, 20, 0..40).is_none());
    assert_eq!(
        filtered.destinations(open).nth(2),
        Some((
            Target::Folder {
                label: "New (2)",
                depth: 1
            },
            Some(Destination {
                parent: Some(child),
                before: None
            }),
        ))
    );
    let plan = filtered.plan_move(open, downward).unwrap();
    assert_eq!(plan.before.as_deref(), Some("search"));
    prefs
        .move_node(
            Folder,
            &roots,
            &plan.source,
            plan.parent.as_deref(),
            plan.before.as_deref(),
        )
        .unwrap();
    let next = prefs.tree(Folder, &roots);
    assert_eq!(next[0].key(), "provider");
    assert_eq!(next[1].key(), "open");
}
