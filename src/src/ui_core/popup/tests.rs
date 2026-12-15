use super::*;

#[test]
fn rounded_diagonal_uses_the_departure_point_on_both_sides() {
    for sign in [-1, 1] {
        let child = Rect {
            left: 531 * sign - 144,
            right: 531 * sign + 144,
            top: 240,
            bottom: 340,
        };
        let row = Rect {
            top: 248,
            bottom: 290,
            ..Rect::default()
        };
        let target = Some(Corridor {
            active: 4,
            row,
            area: child,
            leftward: sign < 0,
        });
        let mut travel = Travel::default();
        let point = |x| Point {
            x: sign * x,
            y: 269 + ((x - 244) * 68 + 71) / 143,
        };
        assert_eq!((point(287).y, point(288).y), (289, 290));
        for x in 244..387 {
            let p = point(x);
            let sibling = p.y >= 290;
            let index = if sibling { 5 } else { 4 };
            assert_eq!(travel.delay(0, index, p, target), sibling, "{p:?}");
        }
        assert!(!travel.delay(0, 5, point(351), target));
    }
}

#[test]
fn full_row_to_third_panel_survives_quantization_and_repositioning() {
    // Actual 144-DPI rectangles: New > Plain text > LOG. Mirror the
    // cascade in both axes and test integer sampling by x and by y.
    for dpi in [96, 120, 144, 168, 192] {
        let px = |value: i32| (value * dpi + 72) / 144;
        for horizontal in [-1, 1] {
            for vertical in [-1, 1] {
                let x = |v| horizontal * px(v);
                let y = |v| vertical * px(v);
                let row = Rect {
                    left: x(1831).min(x(2123)),
                    right: x(1831).max(x(2123)),
                    top: y(385).min(y(427)),
                    bottom: y(385).max(y(427)),
                };
                let child = Rect {
                    left: x(2122).min(x(2410)),
                    right: x(2122).max(x(2410)),
                    top: y(377).min(y(687)),
                    bottom: y(377).max(y(687)),
                };
                let target = Some(Corridor {
                    active: 1,
                    row,
                    area: child,
                    leftward: horizontal < 0,
                });
                for (start_x, start_y, end_x) in [
                    (1977, 425, 2122),
                    (1977, 420, 2180),
                    (2119, 426, 2122),
                    (1950, 386, 2403),
                ] {
                    let origin = Point {
                        x: x(start_x),
                        y: y(start_y),
                    };
                    let dx = (x(end_x) - origin.x).abs();
                    let dy = (y(658) - origin.y).abs();
                    for steps in [dx, dx.max(dy)] {
                        let mut travel = Travel::default();
                        travel.start(
                            1,
                            1,
                            Point {
                                x: origin.x,
                                y: y(406),
                            },
                        );
                        assert!(!travel.delay(1, 1, origin, target));
                        for step in 1..steps {
                            let offset = |distance| (distance * step + steps / 2) / steps;
                            let point = Point {
                                x: origin.x + horizontal * offset(dx),
                                y: origin.y + vertical * offset(dy),
                            };
                            if (point.x - x(2122)) * horizontal >= 0 {
                                break;
                            }
                            let sibling = !(row.top..row.bottom).contains(&point.y);
                            let index = if sibling { 2 } else { 1 };
                            assert_eq!(
                                travel.delay(1, index, point, target),
                                sibling,
                                "dpi={dpi}, {origin:?} -> {point:?}, child={child:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn mirrored_child_corridor_preserves_diagonal_but_not_reverse_motion() {
    for sign in [-1, 1] {
        let child = Rect {
            left: 100 * sign - 30,
            right: 100 * sign + 30,
            top: -25,
            bottom: 90,
        };
        let start = Point {
            x: 10 * sign,
            y: 10,
        };
        let toward = Point {
            x: 50 * sign,
            y: 55,
        };
        let row = Rect {
            top: 0,
            bottom: 20,
            ..Rect::default()
        };
        assert!(aiming(start.x, row, toward, child, sign < 0));
        assert!(!aiming(toward.x, row, start, child, sign < 0));
        assert!(!aiming(
            start.x,
            row,
            Point {
                x: 15 * sign,
                y: 75
            },
            child,
            sign < 0
        ));
    }
}

#[test]
fn scroll_hit_and_focus_share_geometry_with_separators() {
    let rows = (0..40).map(|i| {
        if i % 3 == 2 {
            RowKind::Separator
        } else {
            RowKind::Item
        }
    });
    let enabled = |i: usize| i.is_multiple_of(3);
    let scale = Scale { dpi: 168 };
    let work = Rect {
        left: -740,
        top: -720,
        right: 0,
        bottom: -400,
    };
    let mut p = Layout::new(
        rows.clone(),
        scale,
        work,
        Anchor::Root(Point { x: -2, y: -450 }),
        345,
    )
    .unwrap();
    p.select(p.navigate(Navigation::End, enabled));
    assert_eq!(p.selected, Some(39));
    assert_eq!(p.bounds(39), Some(p.item(39)));
    assert!(p.bounds(0).is_none());
    assert_eq!(p.navigate(Navigation::Down, enabled), Some(0));
    p.scroll(-2);
    assert_eq!(p.selected, None);
    for i in 0..rows.len() {
        assert_eq!(p.visible().contains(&i), p.bounds(i).is_some());
        if let Some(rect) = p.bounds(i) {
            for y in [rect.top, rect.bottom - 1] {
                assert_eq!(
                    p.hit(Point {
                        x: rect.left + 5,
                        y
                    }),
                    Hit::Item(i)
                );
            }
        }
    }
}

#[test]
fn page_keys_stop_at_the_edges_where_arrow_keys_wrap() {
    use Navigation::*;
    let mut p = Layout::new(
        [RowKind::Item; 10].into_iter(),
        Scale { dpi: 96 },
        Rect {
            left: 0,
            top: 0,
            right: 600,
            bottom: 142,
        },
        Anchor::Root(Point::default()),
        230,
    )
    .unwrap();
    let enabled = |i| i % 2 == 1;
    let view = p.viewport();
    let up = Point {
        x: view.left,
        y: view.top - 1,
    };
    let down = Point {
        x: view.left,
        y: view.bottom,
    };
    assert_eq!(p.visible(), 0..3);
    assert_eq!(p.hit(up), Hit::None);
    assert_eq!(p.hit(down), Hit::Scroll(1));
    assert_eq!(
        p.hit(Point {
            x: view.right,
            y: view.top
        }),
        Hit::None
    );
    assert_eq!(p.navigate(Home, |_| false), None);
    p.select(p.navigate(Home, enabled));
    assert_eq!(p.selected, Some(1));
    assert_eq!(p.navigate(Up, enabled), Some(9));
    p.select(p.navigate(PageDown, enabled));
    assert_eq!(p.selected, Some(7));
    p.select(p.navigate(PageDown, enabled));
    assert_eq!(p.selected, Some(9));
    assert_eq!(p.visible(), 7..10);
    assert_eq!(p.hit(up), Hit::Scroll(-1));
    assert_eq!(p.hit(down), Hit::None);
    assert_eq!(p.navigate(Down, enabled), Some(1));
    assert_eq!(p.navigate(PageUp, enabled), Some(3));
}

#[test]
fn cascades_align_to_the_active_row_and_continue_in_the_open_direction() {
    for dpi in [96, 120, 144, 168, 192] {
        let scale = Scale { dpi };
        let work = Rect {
            left: -2400,
            top: -1080,
            right: 0,
            bottom: 0,
        };
        let open = |anchor| {
            Layout::new(
                [RowKind::Item; 4].into_iter(),
                scale,
                work,
                anchor,
                scale.px(240),
            )
            .unwrap()
        };
        for (x, leftward) in [(work.left, false), (work.right - 1, true)] {
            let mut page = open(Anchor::Root(Point { x, y: -800 }));
            for _ in 0..2 {
                page.select(Some(2));
                let child = open(page.child_anchor(2));
                assert_eq!(child.leftward, leftward);
                assert_eq!(child.item(0).top, page.item(2).top);
                if leftward {
                    assert_eq!(child.area.right, page.area.left + 1);
                } else {
                    assert_eq!(child.area.left, page.area.right - 1);
                }
                let corridor = page.corridor(&child).unwrap();
                assert_eq!(corridor.row, page.item(2));
                assert_eq!(corridor.area, child.area);
                page = child;
            }
        }
    }
}
