use super::*;
use crate::Design;

const HEADER: i32 = 48;

#[test]
fn narrow_navigation_leaves_a_drag_target() {
    for w in 380..532 {
        let l = Layout::fit(96, w, 410, HEADER);
        assert!(l.at(MENUS).right + DRAG_GAP <= w - CLOSE_SPACE);
        for id in APPEAR..=MENUS {
            let bounds = l.at(id);
            assert!(
                bounds.right - bounds.left
                    >= text_width(label(id)) + if l.nav_icons() { 30 } else { 12 }
            );
        }
    }
}

#[test]
fn archive_controls_fit_at_every_navigation_breakpoint() {
    for w in 380..=672 {
        let l = Layout::fit(96, w, 312, HEADER).with_archives();
        if !l.sidebar() {
            assert!(l.at(ARCHIVES).right + DRAG_GAP <= w - CLOSE_SPACE);
        } else {
            assert!(l.preview().top >= l.at(ARCHIVES).bottom);
        }
        let targets = (APPEAR..=ARCHIVES)
            .chain([
                HISTORY,
                STATUS,
                OPEN_ARCHIVE_FOLDER,
                CREATE_ARCHIVE,
                DELETE_ARCHIVE,
                LOAD_ARCHIVE,
                CANCEL,
            ])
            .map(|id| (id, l.bounds(id)))
            .collect::<Vec<_>>();
        disjoint(l, &targets);
        assert!(!l.bounds(LOAD_ARCHIVE).overlaps(l.bounds(CONFIRM_LOAD)));
        assert!(!l.bounds(DELETE_ARCHIVE).overlaps(l.bounds(CONFIRM_DELETE)));
        for id in [
            CREATE_ARCHIVE,
            DELETE_ARCHIVE,
            CONFIRM_DELETE,
            OPEN_ARCHIVE_FOLDER,
        ] {
            assert!(l.at(id).right - l.at(id).left >= text_width(label(id)) + 12);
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
fn all_pages_have_disjoint_targets_after_dpi_rounding() {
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
            for page in (APPEAR..=MENUS).chain([ICONS]) {
                let targets: Vec<_> = controls()
                    .filter(|&id| visible(id, page, design, true))
                    .map(|id| (id, l.bounds(id)))
                    .collect();
                disjoint(l, &targets);
            }
        }
        for id in FIRST_THEME..LAST_THEME {
            let a = l.bounds(id);
            let b = l.bounds(id + 1);
            assert!(a.right < b.left || a.bottom < b.top);
        }
        for id in [FAMILY, POINTS, SCOPE] {
            let closed = l.bounds(id);
            assert!(l.dropdown_height(id).unwrap() > closed.bottom - closed.top);
        }
    }
}

#[test]
fn desktop_grid_has_legible_presets_and_two_independent_tracks() {
    for width in 380..=672 {
        let l = Layout::fit(96, width, 312, HEADER);
        for id in GRID_SYSTEM..=GRID_CUSTOM {
            let r = l.at(id);
            assert!(r.right - r.left >= text_width(label(id)) + 12);
            assert!(r.top > l.at(SYSTEM).bottom && r.bottom < l.at(GRID_WIDTH).top);
        }
        for id in [GRID_WIDTH, GRID_HEIGHT] {
            let r = l.at(id);
            assert!(r.right - r.left >= 64 && r.bottom < l.at(BADGES).top);
        }
    }
}

#[test]
fn registered_cards_fit_every_supported_picker_size() {
    for count in 2..=9 {
        for (dpi, w, h) in [
            (96, 380, 312),
            (96, 532, 312),
            (120, 666, 750),
            (144, 1920, 1080),
        ] {
            let l = Layout::for_work_area(dpi, w, h, HEADER);
            let mut targets = vec![];
            for i in 0..count {
                let id = FIRST_THEME + i;
                let r = l.theme_option(id, count);
                assert!(
                    r.right - r.left >= 80 && r.bottom - r.top >= 44,
                    "{count}: {r:?}"
                );
                targets.push((id, l.scale(r)));
            }
            for id in [
                RENDERER_TITLE,
                WINDOWS_MENU,
                CUSTOM_MENU,
                DAY,
                NIGHT,
                WALLPAPER_BLUR,
            ] {
                let r = l.theme_option(id, count);
                assert!(r.right - r.left >= if id == WALLPAPER_BLUR { 152 } else { 64 });
                targets.push((id, l.scale(r)));
            }
            disjoint(l, &targets);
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
                .filter(|&id| visible(id, MENUS, Design::INITIAL, true) && id != TREE)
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
