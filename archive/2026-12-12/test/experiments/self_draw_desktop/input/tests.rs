use super::*;

const PLAIN: Modifiers = Modifiers {
    ctrl: false,
    shift: false,
    alt: false,
};
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    ..PLAIN
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..PLAIN
};
const BOTH: Modifiers = Modifiers {
    ctrl: true,
    shift: true,
    ..PLAIN
};

#[cfg(windows)]
#[test]
fn keyboard_range_preserves_anchor_and_ctrl_space_only_toggles_focus() {
    let mut input = Input { active: true, ..Input::default() };
    let rows = [8, 3, 11];
    input.select_loose_target(&rows, 8, PLAIN, false);
    input.select_loose_target(&rows, 11, SHIFT, false);
    assert_eq!(input.anchor(), Some(8));
    assert_eq!(input.selected(), &BTreeSet::from(rows));
    input.select_loose_target(&rows, 11, CTRL, true);
    assert_eq!(input.focus(), Some(11));
    assert_eq!(input.selected(), &BTreeSet::from([8, 3]));
}

const fn pt(x: i32, y: i32) -> Point {
    Point { x, y }
}

const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

const A: Point = pt(40, 40);
const B: Point = pt(140, 40);
const C: Point = pt(40, 140);
const FOLDER: Point = pt(140, 140);
const FILE: Point = pt(240, 240);
const MARGIN: Point = pt(-12, -2);
const GRID: Grid = Grid {
    bounds: rect(-20, -10, 345, 340),
    origin: pt(10, 20),
    step: pt(100, 100),
};

#[test]
fn layer_coverage_controls_pointer_marquee_and_activation() {
    let mut driver = Driver::new();
    let mut lower = driver.items[0];
    lower.image = rect(32, 35, 80, 55);
    lower.icon = lower.image;
    lower.label = rect(32, 55, 80, 73);
    lower.expanded_label = lower.label;
    lower.label_ink = lower.label;
    lower.expanded_label_ink = lower.label;
    let mut upper = lower;
    upper.id = 41;
    upper.image = rect(32, 35, 57, 55);
    upper.icon = upper.image;
    upper.label = rect(32, 55, 57, 73);
    upper.expanded_label = upper.label;
    upper.label_ink = upper.label;
    upper.expanded_label_ink = upper.label;
    let items = [upper, lower]; // Lower deliberately sorts last.
    let layers = LayerMask {
        upper: BTreeSet::from([upper.id]),
        desktop_stack: Default::default(),
        chrome: vec![rect(20, 12, 95, 34)],
        lower_covers: Vec::new(),
        decoration_labels: Vec::new(),
        references: BTreeSet::new(),
    };
    let layout = Layout {
        items: &items,
        grid: GRID,
        padded_drop_targets: false,
        layers: Some(&layers),
    };
    let covered = pt(43, 45);
    let exposed = pt(70, 45);
    assert_eq!(driver.state.hit(&layout, covered), Some(upper.id));
    assert_eq!(driver.state.hit(&layout, exposed), Some(lower.id));
    assert_eq!(driver.state.hit(&layout, pt(43, 28)), None);
    let mut send = |event| driver.state.handle(&layout, driver.limits, event);
    send(Event::LeftDown(exposed, PLAIN, 10));
    assert!(send(Event::LeftUp(exposed, PLAIN, 11)).is_none());
    // The expanded/focused lower item still cannot rise above the box.
    send(Event::LeftDown(covered, PLAIN, 20));
    assert!(send(Event::LeftUp(covered, PLAIN, 21)).is_none());
    send(Event::LeftDown(covered, PLAIN, 30));
    assert!(
        matches!(send(Event::LeftUp(covered, PLAIN, 31)), Some(Action::Open(ids)) if ids == [upper.id])
    );
    send(Event::RightDown(exposed));
    assert!(
        matches!(send(Event::RightUp(exposed)), Some(Action::Context {target:ContextTarget::Items(ids),..}) if ids == [lower.id])
    );
    send(Event::LeftDown(pt(25, 35), PLAIN, 500));
    send(Event::Move(pt(52, 65), PLAIN));
    send(Event::LeftUp(pt(52, 65), PLAIN, 520));
    assert_eq!(driver.state.selected(), &BTreeSet::from([upper.id]));
    let opaque = LayerMask {
        desktop_stack: Default::default(),
        lower_covers: vec![rect(20, 34, 95, 90)],
        upper: layers.upper.clone(),
        chrome: layers.chrome.clone(),
        decoration_labels: Vec::new(),
        references: BTreeSet::new(),
    };
    let layout = Layout {
        layers: Some(&opaque),
        ..layout
    };
    assert_eq!(driver.state.hit(&layout, exposed), None);
    assert!(!layout.exposed(&lower, None));
}

#[test]
fn a_label_collision_never_leaves_a_hidden_text_hit_or_changes_its_icon() {
    let driver = Driver::new();
    let lower = driver.items[0];
    let mut upper = driver.items[1];
    upper.label = rect(65, lower.label.top, 107, lower.label.bottom);
    upper.label_ink = upper.label;
    let layers = LayerMask {
        upper: BTreeSet::from([upper.id]),
        ..Default::default()
    };
    let items = [upper, lower];
    let layout = Layout {
        items: &items,
        grid: GRID,
        padded_drop_targets: false,
        layers: Some(&layers),
    };
    let former_text = pt(lower.label.left + 3, lower.label.top + 2);
    assert!(layout.suppresses_label(&lower, None));
    assert!(!layout.suppresses_label(&upper, None));
    assert_eq!(driver.state.hit(&layout, former_text), None);
    assert_eq!(driver.state.hit(&layout, A), Some(lower.id));
    let band = rect(
        former_text.x,
        former_text.y,
        former_text.x + 1,
        former_text.y + 1,
    );
    assert!(!layout.exposed_in(&lower, band, None, true));
    let restored = [driver.items[1], lower];
    let layout = Layout {
        items: &restored,
        ..layout
    };
    assert!(!layout.suppresses_label(&lower, None));
    assert_eq!(driver.state.hit(&layout, former_text), Some(lower.id));
    assert!(layout.exposed_in(&lower, band, None, true));
    assert_eq!(driver.state.hit(&layout, A), Some(lower.id));
}

struct Driver {
    state: Input,
    limits: Limits,
    items: [Item; 5],
}

impl Driver {
    fn new() -> Self {
        let make = |id, col, row, folder| {
            let (x, y) = (10 + col * 100, 20 + row * 100);
            let label = rect(x + 12, y + 55, x + 80, y + 73);
            let image = rect(x + 25, y + 5, x + 65, y + 45);
            Item {
                id,
                image,
                icon: image,
                label,
                expanded_label: label,
                label_ink: label,
                expanded_label_ink: label,
                cell: pt(x, y),
                folder,
            }
        };
        let mut d = Self {
            state: Input::default(),
            limits: Limits {
                double_ms: 500,
                double_width: 6,
                double_height: 8,
                drag_width: 4,
                drag_height: 4,
                single_click: false,
            },
            items: [
                make(10, 0, 0, false),
                make(30, 0, 1, false),
                make(20, 1, 0, false),
                make(40, 1, 1, true),
                make(50, 2, 2, false),
            ],
        };
        d.quiet(Event::Focus(true));
        d
    }

    fn fire(&mut self, event: Event) -> Option<Action> {
        self.state.handle(
            &Layout {
                items: &self.items,
                grid: GRID,
                padded_drop_targets: true,
                layers: None,
            },
            self.limits,
            event,
        )
    }

    fn quiet(&mut self, event: Event) {
        assert_eq!(self.fire(event), None, "{event:?}");
    }

    fn click(&mut self, p: Point, modifiers: Modifiers, t: u32) -> Option<Action> {
        self.quiet(Event::LeftDown(p, modifiers, t));
        self.fire(Event::LeftUp(p, modifiers, t.wrapping_add(20)))
    }

    fn selection(&self, expected: &[usize]) {
        assert_eq!(
            self.state.selected().iter().copied().collect::<Vec<_>>(),
            expected
        );
    }

    fn group(&mut self) {
        assert_eq!(self.click(A, PLAIN, 10), None);
        assert_eq!(self.click(C, CTRL, 50), None);
        self.selection(&[10, 30]);
    }

    fn idle(&self) {
        assert!(!self.state.tracking());
        assert_eq!(self.state.marquee(), None);
        assert_eq!(self.state.drag(), None);
    }

    fn original_cells(&self) {
        assert_eq!(
            self.items.each_ref().map(|i| i.cell),
            [
                pt(10, 20),
                pt(10, 120),
                pt(110, 20),
                pt(110, 120),
                pt(210, 220),
            ]
        );
    }
}

#[test]
fn icon_and_text_hit_but_their_gap_and_cell_edges_are_blank() {
    let mut d = Driver::new();
    for p in [A, pt(40, 80)] {
        assert_eq!(d.click(p, PLAIN, 1_000), None);
        d.selection(&[10]);
        d.quiet(Event::Key(Key::Escape, PLAIN));
    }
    for blank in [pt(40, 70), pt(80, 40), pt(90, 80), MARGIN] {
        assert_eq!(d.click(A, PLAIN, 2_000), None);
        d.quiet(Event::LeftDown(blank, PLAIN, 3_000));
        d.selection(&[]);
        assert_eq!(d.state.focus(), None);
        assert!(d.state.tracking());
        d.quiet(Event::LeftUp(blank, PLAIN, 3_020));
        d.idle();
    }
}

#[test]
fn frontmost_expanded_label_wins_an_overlap_with_a_neighboring_icon() {
    let mut d = Driver::new();
    assert_eq!(d.click(A, PLAIN, 100), None);
    d.items[0].expanded_label = rect(35, 75, 60, 165);
    d.quiet(Event::RightDown(C));
    assert_eq!(
        d.fire(Event::RightUp(C)),
        Some(Action::Context {
            target: ContextTarget::Items(vec![10]),
            point: C
        })
    );
    d.quiet(Event::RightDown(pt(60, 140)));
    assert_eq!(
        d.fire(Event::RightUp(pt(60, 140))),
        Some(Action::Context {
            target: ContextTarget::Items(vec![30]),
            point: pt(60, 140)
        })
    );
}

#[test]
fn clicking_selected_member_waits_for_release_but_drag_keeps_the_group() {
    let mut d = Driver::new();
    d.group();
    d.quiet(Event::LeftDown(A, PLAIN, 500));
    d.selection(&[10, 30]);
    d.quiet(Event::Move(pt(A.x + 3, A.y), PLAIN));
    d.selection(&[10, 30]);
    assert_eq!(d.state.drag(), None);
    d.quiet(Event::LeftUp(pt(A.x + 3, A.y), PLAIN, 520));
    d.selection(&[10]);
    assert_eq!(d.state.anchor(), Some(10));
    assert_eq!(d.state.focus(), Some(10));

    assert_eq!(d.click(C, CTRL, 600), None);
    d.quiet(Event::LeftDown(A, PLAIN, 700));
    d.quiet(Event::Move(pt(A.x + 4, A.y), PLAIN));
    assert!(d.state.drag().is_some());
    d.quiet(Event::Move(A, PLAIN));
    assert!(d.state.drag().is_some());
    d.quiet(Event::LeftUp(A, PLAIN, 750));
    d.selection(&[10, 30]);
    d.idle();
    d.original_cells();
}

#[test]
fn double_click_emits_one_open_and_uses_down_times_and_both_axis_tolerances() {
    let mut d = Driver::new();
    assert_eq!(d.click(A, PLAIN, u32::MAX - 200), None);
    d.quiet(Event::Cancel); // normal ReleaseCapture notification
    d.quiet(Event::LeftDown(pt(A.x + 3, A.y + 4), PLAIN, 250));
    assert_eq!(
        d.fire(Event::LeftUp(pt(A.x + 3, A.y + 4), PLAIN, 900)),
        Some(Action::Open(vec![10]))
    );
    d.quiet(Event::LeftUp(A, PLAIN, 901));
    assert_eq!(d.click(A, PLAIN, 920), None);

    for (second, delay) in [
        (pt(A.x + 4, A.y), 100),
        (pt(A.x, A.y + 5), 100),
        (A, 501),
        (B, 100),
    ] {
        let mut d = Driver::new();
        assert_eq!(d.click(A, PLAIN, 1_000), None);
        assert_eq!(d.click(second, PLAIN, 1_000 + delay), None);
    }

    let mut d = Driver::new();
    assert_eq!(d.click(A, PLAIN, 100), None);
    d.quiet(Event::LeftDown(A, PLAIN, 150));
    d.quiet(Event::Move(pt(A.x + 4, A.y), PLAIN));
    d.quiet(Event::LeftUp(A, PLAIN, 160));
    assert_eq!(d.click(A, PLAIN, 200), None);
    d.idle();
}

#[test]
fn single_click_activates_on_release_not_drag_or_repeated_clicks() {
    let mut d = Driver::new();
    d.limits.single_click = true;
    assert_eq!(d.click(A, PLAIN, 100), Some(Action::Open(vec![10])));
    assert_eq!(d.click(A, PLAIN, 200), None);
    assert_eq!(d.click(A, PLAIN, 300), None);
    assert_eq!(d.click(A, PLAIN, 900), Some(Action::Open(vec![10])));
    assert_eq!(d.click(C, CTRL, 1_000), None);
    d.quiet(Event::LeftDown(A, PLAIN, 1_100));
    d.quiet(Event::Move(pt(A.x + 4, A.y), PLAIN));
    d.quiet(Event::LeftUp(A, PLAIN, 1_130));
    d.selection(&[10, 30]);
    d.idle();
}

#[test]
fn marquee_is_bidirectional_on_both_axes_and_shrinks_from_the_original_selection() {
    let corners = [pt(15, 23), pt(205, 23), pt(15, 105), pt(205, 105)];
    for (a, b) in [(0, 3), (1, 2), (2, 1), (3, 0)] {
        let mut d = Driver::new();
        d.quiet(Event::LeftDown(corners[a], PLAIN, 1_000));
        assert_eq!(d.state.marquee(), None);
        d.quiet(Event::Move(corners[b], PLAIN));
        assert_eq!(d.state.marquee(), Some(rect(15, 23, 206, 106)));
        d.selection(&[10, 20]);
        d.quiet(Event::LeftUp(corners[b], PLAIN, 1_050));
        d.idle();
    }
    let mut d = Driver::new();
    d.quiet(Event::LeftDown(corners[0], PLAIN, 1_000));
    d.quiet(Event::Move(pt(204, 205), PLAIN));
    d.selection(&[10, 20, 30, 40]);
    d.quiet(Event::Move(pt(95, 108), PLAIN));
    d.selection(&[10]);
    d.quiet(Event::Move(corners[0], PLAIN));
    d.selection(&[]);
    d.quiet(Event::LeftUp(corners[3], PLAIN, 1_050));
    d.selection(&[10, 20]);
    d.idle();
}

#[test]
fn shrinking_marquee_keeps_the_prior_keyboard_focus() {
    let mut d = Driver::new();
    let blank = pt(15, 105);
    let wide = pt(205, 23);
    let narrow = pt(95, 23);
    assert_eq!(d.click(B, PLAIN, 100), None);
    d.quiet(Event::LeftDown(blank, PLAIN, 200));
    d.quiet(Event::Move(wide, PLAIN));
    d.selection(&[10, 20]);
    assert_eq!((d.state.focus(), d.state.anchor()), (Some(20), Some(20)));
    for event in [
        Event::Move(narrow, PLAIN),
        Event::LeftUp(narrow, PLAIN, 250),
    ] {
        d.quiet(event);
        d.selection(&[10]);
        assert_eq!((d.state.focus(), d.state.anchor()), (Some(20), Some(10)));
    }
    d.idle();
    // Ctrl+Right continues from B, reaching the next item to its right,
    // without changing A's selection or range anchor.
    d.quiet(Event::Key(Key::Right, CTRL));
    d.selection(&[10]);
    assert_eq!((d.state.focus(), d.state.anchor()), (Some(50), Some(10)));
    assert_eq!(
        d.fire(Event::Key(Key::Enter, PLAIN)),
        Some(Action::Open(vec![10]))
    );
}

#[test]
fn expanded_labels_do_not_make_a_shrinking_marquee_stick() {
    let mut d = Driver::new();
    d.items[0].expanded_label.bottom = 119;
    d.quiet(Event::LeftDown(pt(15, 115), PLAIN, 1_000));
    d.quiet(Event::Move(pt(70, 20), PLAIN));
    d.selection(&[10]);
    d.quiet(Event::Move(pt(70, 108), PLAIN));
    d.selection(&[]);
    d.quiet(Event::LeftUp(pt(70, 108), PLAIN, 1_020));
    d.selection(&[]);
    d.idle();
}

#[test]
fn marquee_modifiers_are_live_and_cancel_restores_selection_focus_and_anchor() {
    let mut d = Driver::new();
    assert_eq!(d.click(FILE, PLAIN, 100), None);
    assert_eq!(d.click(A, CTRL, 200), None);
    d.quiet(Event::LeftDown(pt(15, 23), CTRL, 300));
    d.selection(&[10, 50]);
    d.quiet(Event::Move(pt(205, 105), CTRL));
    d.selection(&[20, 50]);
    assert_eq!((d.state.focus(), d.state.anchor()), (Some(20), Some(20)));
    d.quiet(Event::Modifiers(SHIFT));
    d.selection(&[10, 20, 50]);
    assert_eq!((d.state.focus(), d.state.anchor()), (Some(10), Some(10)));
    d.quiet(Event::Modifiers(PLAIN));
    d.selection(&[10, 20]);
    d.quiet(Event::Key(Key::Escape, PLAIN));
    d.selection(&[10, 50]);
    assert_eq!(d.state.focus(), Some(10));
    assert_eq!(d.state.anchor(), Some(10));
    d.quiet(Event::LeftUp(pt(205, 105), PLAIN, 380));
    d.idle();
}

#[test]
fn group_reorder_uses_release_position_keeps_offsets_and_reuses_vacated_cells() {
    let mut d = Driver::new();
    d.group();
    d.quiet(Event::LeftDown(A, PLAIN, 100));
    d.quiet(Event::Move(pt(49, 40), PLAIN));
    assert_eq!(d.state.drag().unwrap().placements, vec![]);
    let gap = pt(140, 70);
    // The visible preview is exactly the result of the same release.
    d.quiet(Event::Move(gap, PLAIN));
    let preview = d.state.drag().unwrap().clone();
    assert_eq!(preview.delta, pt(100, 30));
    assert_eq!(preview.target, None);
    assert_eq!(
        preview.placements,
        vec![
            Placement {
                id: 10,
                cell: pt(110, 20)
            },
            Placement {
                id: 30,
                cell: pt(110, 120)
            },
            Placement {
                id: 20,
                cell: pt(10, 20)
            },
            Placement {
                id: 40,
                cell: pt(10, 120)
            },
        ]
    );
    d.quiet(Event::Move(pt(49, 40), PLAIN));
    assert_eq!(
        d.fire(Event::LeftUp(gap, PLAIN, 160)),
        Some(Action::Reorder(preview.placements))
    );
    d.selection(&[10, 30]);
    d.idle();
    d.original_cells(); // only the host can commit this action
}

#[test]
fn occupied_destinations_use_the_nearest_vacated_grid_cell_with_a_stable_tie() {
    let d = Driver::new();
    let grid = Grid {
        bounds: rect(-20, -10, 445, 340),
        ..GRID
    };
    let item = |id, x, y| Item {
        id,
        image: rect(x + 25, y + 5, x + 65, y + 45),
        cell: pt(x, y),
        ..d.items[0]
    };
    let plan = |items: &[Item], dx, dy| {
        let mut grid = drag::DragGrid::new(
            &Layout {
                items,
                grid,
                padded_drop_targets: true,
                layers: None,
            },
            &BTreeSet::from([10, 20]),
        )?;
        let delta = grid.snap(pt(dx, dy))?;
        let mut cells = Vec::new();
        grid.fill(delta, &mut cells);
        Some(cells)
    };
    let places = |values: &[(usize, i32, i32)]| {
        values
            .iter()
            .map(|&(id, x, y)| Placement { id, cell: pt(x, y) })
            .collect::<Vec<_>>()
    };

    let mut items = [
        item(20, 210, 20), // right comes first in the original layout
        item(10, 10, 20),
        item(30, 110, 120),
        item(40, 10, 220),
    ];
    assert_eq!(
        plan(&items, 100, 100),
        Some(places(&[(20, 310, 120), (10, 110, 120), (30, 210, 20),]))
    );

    // The moving group reuses one of its old cells, so only the other is
    // truly vacant. The unrelated fourth item never appears in the edit.
    items[1] = item(10, 110, 20);
    items[2] = item(30, 310, 20);
    assert_eq!(
        plan(&items, 100, 0),
        Some(places(&[(20, 310, 20), (10, 210, 20), (30, 110, 20),]))
    );

    items[3] = item(40, 10, 221);
    assert_eq!(
        plan(&items, 100, 0),
        Some(places(&[(20, 310, 20), (10, 210, 20), (30, 110, 20),]))
    );
    // Identities, unlike native coordinates, must be unique.
    items[3] = item(20, 10, 220);
    assert_eq!(plan(&items, 100, 0), None);
}

#[test]
fn group_edge_clamps_once_and_cancel_or_lost_capture_leaves_no_preview() {
    let edge = pt(340, 337);
    for cancel in [
        Event::Cancel,
        Event::Key(Key::Escape, PLAIN),
        Event::Focus(false),
    ] {
        let mut d = Driver::new();
        d.group();
        d.quiet(Event::LeftDown(A, PLAIN, 100));
        d.quiet(Event::Move(edge, PLAIN));
        assert_eq!(
            d.state.drag().unwrap().placements,
            vec![
                Placement {
                    id: 10,
                    cell: pt(210, 120)
                },
                Placement {
                    id: 30,
                    cell: pt(210, 220)
                },
                Placement {
                    id: 50,
                    cell: pt(10, 120)
                },
            ]
        );
        d.quiet(cancel);
        d.quiet(Event::LeftUp(edge, PLAIN, 150));
        d.selection(&[10, 30]);
        d.idle();
        d.original_cells();
    }
}

#[test]
fn new_projection_prunes_disappeared_items_and_resets_pending_gestures() {
    let mut d = Driver::new();
    d.group();
    d.quiet(Event::LeftDown(C, PLAIN, 100));
    d.quiet(Event::Move(FOLDER, PLAIN));
    let without_c = [d.items[0], d.items[2], d.items[3], d.items[4]];
    assert_eq!(
        d.state.handle(
            &Layout {
                items: &without_c,
                grid: GRID,
                padded_drop_targets: true,
                layers: None,
            },
            d.limits,
            Event::LayoutChanged
        ),
        None
    );
    d.selection(&[10]);
    assert_eq!(d.state.focus(), Some(10));
    assert_eq!(d.state.anchor(), Some(10));
    d.quiet(Event::LeftUp(FOLDER, PLAIN, 120));
    d.idle();
    assert_eq!(d.click(A, PLAIN, 200), None);
    d.quiet(Event::LayoutChanged);
    assert_eq!(d.click(A, PLAIN, 300), None);
}

#[test]
fn shell_target_drop_never_reorders_and_invalid_destinations_cancel() {
    let mut d = Driver::new();
    d.group();
    for invalid in [FILE, A, pt(350, 345)] {
        d.quiet(Event::LeftDown(A, PLAIN, 100));
        d.quiet(Event::Move(FOLDER, PLAIN));
        assert_eq!(d.state.drag().unwrap().target, Some(40));
        d.quiet(Event::Move(invalid, PLAIN));
        assert_eq!(d.state.drag().unwrap().target, None);
        assert!(d.state.drag().unwrap().placements.is_empty());
        d.quiet(Event::LeftUp(invalid, PLAIN, 160));
        d.idle();
    }
    d.quiet(Event::LeftDown(A, PLAIN, 200));
    d.quiet(Event::Move(FOLDER, PLAIN));
    assert_eq!(d.state.drag().unwrap().target, Some(40));
    assert!(d.state.drag().unwrap().placements.is_empty());
    assert_eq!(
        d.fire(Event::LeftUp(FOLDER, PLAIN, 240)),
        Some(Action::Drop {
            items: vec![10, 30],
            target: 40
        })
    );
    d.quiet(Event::LeftUp(FOLDER, PLAIN, 250));
    d.selection(&[10, 30]);
    d.original_cells();
    d.idle();
}

#[test]
fn fixture_shell_drop_keeps_the_existing_folder_hit_padding() {
    let mut d = Driver::new();
    d.items[3].icon.left = 115;
    let padding = pt(120, FOLDER.y);
    assert!(!d.items[3].image.contains(padding));
    d.quiet(Event::LeftDown(A, PLAIN, 100));
    assert_eq!(
        d.fire(Event::LeftUp(padding, PLAIN, 150)),
        Some(Action::Drop {
            items: vec![10],
            target: 40
        })
    );
}

#[test]
fn right_click_preserves_the_group_and_separates_item_from_background_commands() {
    let mut d = Driver::new();
    d.group();
    for (p, ids) in [(A, vec![10, 30]), (B, vec![20]), (B, vec![20])] {
        d.quiet(Event::RightDown(p));
        d.selection(&ids);
        assert_eq!(
            d.fire(Event::RightUp(p)),
            Some(Action::Context {
                target: ContextTarget::Items(ids),
                point: p
            })
        );
        d.idle();
    }
    d.quiet(Event::RightDown(MARGIN));
    d.selection(&[]);
    assert_eq!(
        d.fire(Event::RightUp(MARGIN)),
        Some(Action::Context {
            target: ContextTarget::Background,
            point: MARGIN
        })
    );
    assert_eq!(d.state.focus(), None);
    d.quiet(Event::RightDown(B));
    d.quiet(Event::Move(pt(B.x + 4, B.y), PLAIN));
    d.quiet(Event::RightUp(B));
    d.idle();
}

#[test]
fn keyboard_actions_share_focus_and_focus_loss_only_hides_the_focus_marker() {
    let mut d = Driver::new();
    d.quiet(Event::Key(Key::Left, PLAIN));
    d.selection(&[10]);
    d.quiet(Event::Key(Key::Right, CTRL));
    d.selection(&[10]);
    assert_eq!(d.state.focus(), Some(20));
    assert_eq!(d.state.anchor(), Some(10));
    d.quiet(Event::Key(Key::Down, SHIFT));
    d.selection(&[10, 20, 30, 40]);
    assert_eq!(d.state.focus(), Some(40));
    d.quiet(Event::Key(Key::Up, SHIFT));
    d.selection(&[10, 20]);
    assert_eq!(d.state.anchor(), Some(10));
    d.quiet(Event::Focus(false));
    d.selection(&[10, 20]);
    assert_eq!(d.state.focus(), None);
    d.quiet(Event::Key(Key::Enter, PLAIN));
    d.quiet(Event::Focus(true));
    assert_eq!(d.state.focus(), Some(20));
    d.quiet(Event::Key(Key::A, CTRL));
    d.selection(&[10, 20, 30, 40, 50]);
    assert_eq!(d.state.focus(), Some(20));
    assert_eq!(
        d.fire(Event::Key(Key::Enter, PLAIN)),
        Some(Action::Open(vec![10, 30, 20, 40, 50]))
    );
    let menu = Some(Action::Context {
        target: ContextTarget::Items(vec![10, 30, 20, 40, 50]),
        point: pt(122, 93),
    });
    assert_eq!(d.fire(Event::Key(Key::Menu, PLAIN)), menu);
    d.quiet(Event::Key(Key::F10, PLAIN));
    assert_eq!(d.fire(Event::Key(Key::F10, SHIFT)), menu);
    d.quiet(Event::Key(Key::Escape, PLAIN));
    d.selection(&[]);
    assert_eq!(d.state.focus(), None);
    assert_eq!(
        d.fire(Event::Key(Key::Menu, PLAIN)),
        Some(Action::Context {
            target: ContextTarget::Background,
            point: pt(-20, -10)
        })
    );
}

#[test]
fn ctrl_toggle_and_shift_ranges_reuse_anchor_without_leaving_expanded_items_selected() {
    let mut d = Driver::new();
    assert_eq!(d.click(FILE, PLAIN, 100), None);
    assert_eq!(d.click(A, CTRL, 200), None);
    d.selection(&[10, 50]);
    assert_eq!(d.click(FOLDER, BOTH, 300), None);
    d.selection(&[10, 20, 30, 40, 50]);
    assert_eq!(d.click(B, BOTH, 400), None);
    d.selection(&[10, 20, 50]);
    assert_eq!(d.state.anchor(), Some(10));
    assert_eq!(d.state.focus(), Some(20));
    assert_eq!(d.click(B, CTRL, 500), None);
    d.selection(&[10, 50]);
    assert_eq!(d.state.focus(), Some(20));
    assert_eq!(d.state.anchor(), Some(20));
    assert_eq!(d.click(FOLDER, SHIFT, 600), None);
    d.selection(&[20, 30, 40]);
    assert_eq!(d.state.anchor(), Some(20));
}
#[test]
fn rename_requires_one_selected_file_and_never_replaces_double_click() {
    let mut d = Driver::new();
    let label = pt(40, 80);
    assert_eq!(d.fire(Event::Key(Key::F2, PLAIN)), None);
    assert_eq!(d.click(A, PLAIN, 100), None);
    assert_eq!(d.fire(Event::Key(Key::F2, PLAIN)), Some(Action::Rename(10)));
    assert_eq!(d.click(A, PLAIN, 1000), None);
    assert_eq!(
        d.click(label, PLAIN, 2000),
        Some(Action::RenameAfterClick(10))
    );
    assert_eq!(d.click(label, PLAIN, 2110), Some(Action::Open(vec![10])));
    d.quiet(Event::Key(Key::Escape, PLAIN));
    assert_eq!(d.click(label, PLAIN, 3100), None);
    assert_eq!(d.click(label, PLAIN, 3210), Some(Action::Open(vec![10])));
    d.group();
    assert_eq!(d.fire(Event::Key(Key::F2, PLAIN)), None);
}
