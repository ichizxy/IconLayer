use super::*;

const HEADER: i32 = 48;

#[test]
fn picker_follows_the_labels_even_when_the_longest_one_moves() {
    // The last icon-free width is particularly sensitive to an unusually
    // wide first button: the free space, not that button's width, must win.
    for w in [380, 531, 532, 659, 660, 672] {
        let reference = Layout::fit(96, w, 410, HEADER);
        let mut designs = Design::ALL;
        for _ in 0..designs.len() {
            designs.rotate_left(1);
            let mut l = reference;
            l.label_widths = designs.map(|design| text_width(design.label()));
            let mut left = reference.at(FIRST_DESIGN).left;
            assert!(l.at(MENUS).right + 12 <= left);
            assert_eq!(l.search(), reference.search());
            let mut spare = None;
            for (i, design) in designs.iter().enumerate() {
                let id = FIRST_DESIGN + i as i32;
                let r = l.at(id);
                assert_eq!(r.left, left);
                let width = design.label().chars().count() as i32 * BODY_DIP;
                let pad = r.right - r.left - width;
                assert!(pad >= 10);
                assert_eq!(*spare.get_or_insert(pad), pad);
                let icon = l.picker_icon(id);
                assert_eq!(icon.is_some(), w >= 660);
                if let Some(icon) = icon {
                    assert!(icon.x >= 0 && icon.x < icon.text_left);
                    assert!(icon.text_left + width <= r.right - r.left);
                }
                left = r.right;
            }
            assert_eq!(left, w - 52);
        }
    }
}

fn disjoint(l: Layout, targets: &[(i32, Rect)]) {
    for (i, &(id, r)) in targets.iter().enumerate() {
        assert!(
            r.left >= 0 && r.top >= 0 && r.right <= l.px(l.w) && r.bottom <= l.px(l.h),
            "control {id}: {r:?} outside {l:?}"
        );
        assert!(
            r.left < r.right && r.top < r.bottom,
            "empty control {id}: {r:?}"
        );
        for &(other, s) in &targets[..i] {
            assert!(!r.overlaps(s), "{id} {r:?} overlaps {other} {s:?} in {l:?}");
        }
    }
}

#[test]
fn both_pages_have_disjoint_targets_after_dpi_rounding() {
    for (dpi, w, h) in [
        (96, 380, 312),
        (96, 531, 410),
        (96, 532, 410),
        (120, 666, 750),
        (144, 600, 590),
        (168, 1176, 1106),
        (192, 2560, 1440),
        (192, 520, 408),
    ] {
        let window = Layout::for_work_area(dpi, w, h, HEADER);
        let l = Layout::fit(window.dpi, window.px(window.w), window.px(window.h), HEADER);
        assert!(l.px(l.w) <= w && l.px(l.h) <= h);
        assert_eq!(l.sidebar(), l.w >= 532);
        assert_eq!(l.nav_icons(), l.w >= 436);
        for design in Design::ALL {
            for menus in [false, true] {
                let targets: Vec<_> = controls()
                    .filter(|&id| visible(id, menus, design))
                    .map(|id| (id, l.bounds(id)))
                    .collect();
                disjoint(l, &targets);
            }
        }
        for id in FIRST_DESIGN..LAST_DESIGN {
            assert_eq!(l.bounds(id).right, l.bounds(id + 1).left);
        }
        for id in [FAMILY, POINTS, SCOPE] {
            let closed = l.bounds(id);
            assert!(l.dropdown_height(id).unwrap() > closed.bottom - closed.top);
        }
    }
}

#[test]
fn tree_reserves_notice_and_restore_before_sizing_visible_rows() {
    for (dpi, w, h) in [(96, 380, 312), (120, 665, 750), (144, 1008, 948)] {
        let l = Layout::fit(dpi, w, h, HEADER);
        let clear = l.tree(None, false, false);
        assert_eq!(clear.tree, l.bounds(TREE));
        let long = "未找到匹配项".repeat(10);
        for (text, empty, restore, lines) in [
            ("已移动", false, false, 1),
            ("待识别", false, true, 1),
            (long.as_str(), false, true, 2),
            (long.as_str(), true, true, 2),
            (long.as_str(), true, false, 2),
        ] {
            let g = l.tree(Some(text), empty, restore);
            let mut targets: Vec<_> = controls()
                .filter(|&id| visible(id, true, Design::INITIAL) && id != TREE)
                .map(|id| (id, l.bounds(id)))
                .collect();
            targets.push((NOTICE, g.notice));
            let height = g.notice.bottom - g.notice.top;
            assert!((height - l.px(lines * 20 + 3)).abs() <= 1);
            if restore {
                targets.push((RESTORE, g.restore));
                assert!(g.notice.right < g.restore.left);
            }
            if empty {
                let center = clear.tree.middle().y;
                assert!((g.notice.top..g.notice.bottom).contains(&center));
            } else {
                targets.push((TREE, g.tree));
                assert!(g.tree.top > g.notice.bottom);
                assert_eq!(g.tree.bottom, clear.tree.bottom);
                assert!(g.row_height >= l.px(25) && g.row_height <= l.px(34));
                assert!(g.row_height <= g.tree.bottom - g.tree.top);
            }
            disjoint(l, &targets);
        }
    }
}
