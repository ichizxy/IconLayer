use super::{File, Observation::*, Previous, mapping};

const LINK: File<u8> = File { id: 1, created: 9 };

#[test]
fn exact_links_win_under_every_enumeration_and_partial_outage() {
    // Ordered subsets include additions, withdrawals, swaps and many-to-many
    // ambiguity. Compare against a small set-difference oracle.
    fn subsets(prefix: Vec<u8>, out: &mut Vec<Vec<u8>>) {
        for name in 0..4 {
            if !prefix.contains(&name) {
                let mut next = prefix.clone();
                next.push(name);
                subsets(next, out);
            }
        }
        out.push(prefix);
    }
    let mut listings = Vec::new();
    subsets(vec![], &mut listings);
    for old in &listings {
        for new in &listings {
            let removed: Vec<_> = old.iter().filter(|n| !new.contains(n)).collect();
            let added = new.iter().filter(|n| !old.contains(n)).count();
            for offline in
                std::iter::once(None).chain(new.iter().filter(|n| old.contains(n)).map(Some))
            {
                let before = old.iter().map(|n| (n, Some(LINK)));
                let now = new.iter().map(|n| {
                    (
                        n,
                        if Some(n) == offline {
                            Retained(LINK)
                        } else {
                            Live(LINK)
                        },
                    )
                });
                let result = mapping(before, now);
                assert_eq!(result.len(), new.len());
                for (&prior, name) in result.iter().zip(new) {
                    let exact = old.iter().position(|n| n == name);
                    let expected = match (offline, removed.as_slice(), added) {
                        (None, [gone], 1) if exact.is_none() => old.iter().position(|n| n == *gone),
                        _ => exact,
                    };
                    assert_eq!(
                        prior, expected,
                        "old={old:?} new={new:?} offline={offline:?} name={name}"
                    );
                }
            }
        }
    }
}

#[test]
fn reuse_does_not_transfer_focus_or_resolve_an_ambiguous_id() {
    let reused = File {
        created: LINK.created + 1,
        ..LINK
    };
    let before = [("a", Some(LINK))];
    for name in ["a", "b"] {
        assert_eq!(
            mapping(before.into_iter(), [(name, Live(reused))].into_iter()),
            [None]
        );
    }
    assert_eq!(
        mapping(
            before.into_iter(),
            [("a", Live(reused)), ("b", Live(LINK))].into_iter()
        ),
        [None, None]
    );
    assert_eq!(
        mapping(
            [("a", Some(LINK)), ("b", Some(reused))].into_iter(),
            [("c", Live(LINK))].into_iter()
        ),
        [None]
    );
}

#[test]
fn an_outage_only_vetoes_renames_for_its_own_file() {
    let other = File { id: 2, ..LINK };
    let before = [("a", Some(LINK)), ("b", Some(LINK)), ("c", Some(other))];
    let now = [("d", Live(LINK)), ("a", Retained(LINK)), ("e", Live(other))];
    assert_eq!(
        mapping(before.into_iter(), now.into_iter()),
        [None, Some(0), Some(2)]
    );
}

#[test]
fn no_row_can_claim_the_same_position_twice() {
    let before = [("a", Some(LINK)), ("v", None), ("p", None), ("x", None)];
    let now = [
        ("a", Live(LINK)),
        ("a", Live(LINK)),
        ("v", Virtual),
        ("v", Virtual),
        ("p", Placeholder),
        ("p", Placeholder),
        ("x", Unresolved),
    ];
    assert_eq!(
        mapping(before.into_iter(), now.into_iter()),
        [Some(0), None, Some(1), None, Some(2), None, None]
    );
}

#[test]
fn partial_merge_prefers_live_aliases_and_keeps_unresolved_first_sightings() {
    let shared = File { id: 2, ..LINK };
    let old = [
        ("off/link", Some(LINK)),
        ("on/sibling", Some(LINK)),
        ("off/shared", Some(shared)),
        ("on/kept", None),
    ];
    let previous = Previous::new(old.into_iter());
    let mut rows = vec![
        ("on/renamed", Live(LINK)),
        ("off/link", Unresolved),
        ("on/shared", Live(shared)),
        ("off/new", Unresolved),
        ("on/kept", Virtual),
    ];
    previous.merge(
        &mut rows,
        |row| row.0,
        true,
        |name| name.starts_with("off/"),
        |id| (old[id].0, Retained(old[id].1.unwrap())),
        |rows| {
            let mut leaves = std::collections::HashSet::new();
            rows.retain(|(name, _)| leaves.insert(name.split_once('/').unwrap().1));
        },
    );
    assert_eq!(
        rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        ["off/link", "on/kept", "on/renamed", "on/shared", "off/new"]
    );
    // The retained link vetoes a sibling rename. The shared leaf is a
    // redirection, while the virtual icon only changed parsing identity.
    let plan = previous.plan(
        rows.iter().copied(),
        true,
        |before, now| old[before].0.split('/').next() == rows[now].0.split('/').next(),
        |before, _| before != 3,
    );
    assert_eq!(plan.layout(), [Some(0), Some(3), None, None, None]);
    assert_eq!(plan.images(), [Some(0), None, None, None, None]);
}

#[test]
fn complete_read_orders_by_name_but_transfers_by_identity() {
    let old = [
        ("gone", Some(LINK)),
        ("replaced", Some(File { id: 2, ..LINK })),
        ("sample", None),
    ];
    let previous = Previous::new(old.into_iter());
    let mut rows = vec![
        ("moved", Live(LINK)),
        ("sample", Placeholder),
        ("new", Unresolved),
        ("replaced", Live(File { id: 3, ..LINK })),
    ];
    previous.merge(
        &mut rows,
        |row| row.0,
        false,
        |_| unreachable!(),
        |_| unreachable!(),
        |_| unreachable!(),
    );
    assert_eq!(
        rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        ["replaced", "sample", "moved", "new"]
    );
    let plan = previous.plan(rows.into_iter(), false, |_, _| unreachable!(), |_, _| true);
    assert_eq!(plan.layout(), [None, Some(2), Some(0), None]);
    assert!(std::ptr::eq(plan.layout(), plan.images()));
}

#[test]
fn redirection_cannot_turn_ambiguous_links_into_a_unique_rename() {
    let old = [("primary/a", Some(LINK)), ("other/b", Some(LINK))];
    let new = [("primary/c", Live(LINK)), ("redirected/d", Live(LINK))];
    for (before, now) in [(&old[..], &new[..1]), (&old[..1], &new[..])] {
        let plan = Previous::new(before.iter().copied()).plan(
            now.iter().copied(),
            true,
            |_, _| unreachable!("neither link was unique before filtering roots"),
            |_, _| unreachable!(),
        );
        assert_eq!(plan.layout(), vec![None; now.len()]);
        assert_eq!(plan.images(), plan.layout());
    }
}
