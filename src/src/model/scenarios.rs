//! Deterministic, window-free acceptance cases, shared by the CLI and cargo test.
use super::*;

#[cfg(test)]
#[path = "memory_tests.rs"]
mod memory_tests;

macro_rules! require {
    ($condition:expr) => {
        if !$condition {
            return Err(format!(
                "{}:{}: {}",
                file!(),
                line!(),
                stringify!($condition)
            ));
        }
    };
}
const PLAIN: Mods = Mods {
    ctrl: false,
    shift: false,
};
const CTRL: Mods = Mods {
    ctrl: true,
    shift: false,
};
const SHIFT: Mods = Mods {
    ctrl: false,
    shift: true,
};
const BOTH: Mods = Mods {
    ctrl: true,
    shift: true,
};

fn screen(id: &str, x: i32, y: i32, width: i32, height: i32, dpi: u32, count: usize) -> Screen {
    Screen {
        id: id.into(),
        work: Rect {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        },
        dpi,
        physical_dpi: dpi,
        line_px: px(dpi, 24),
        checkboxes: true,
        labels: (0..count).map(|i| vec![format!("item-{i}")]).collect(),
    }
}

fn click(d: &mut Desktop, id: usize, mods: Mods) {
    let p = d.center(d.cells[id]);
    d.down(p, mods);
    d.up(p);
}

fn selected(d: &Desktop) -> Vec<usize> {
    d.frames()
        .iter()
        .filter(|f| f.selected && !f.ghost)
        .map(|f| f.id)
        .collect()
}

fn check_layout(d: &Desktop, expected: &[usize]) -> Result<(), String> {
    let frames = d.frames();
    require!(selected(d) == expected);
    require!(frames.len() == d.grids[0].screen.labels.len());
    let mut ids = BTreeSet::new();
    let mut placed = BTreeSet::new();
    for f in &frames {
        require!(!f.ghost && ids.insert(f.id));
        require!(placed.insert((f.icon.left, f.icon.top)));
        let c = d.center(d.cells[f.id]);
        require!(d.hit(c) == Some(f.id) && f.icon.contains(c));
        require!(d.grids.iter().any(|grid| {
            let w = grid.screen.work;
            f.dpi == grid.screen.dpi
                && w.left <= f.bounds.left
                && w.top <= f.bounds.top
                && f.bounds.right <= w.right
                && f.bounds.bottom <= w.bottom
        }));
    }
    require!(ids.into_iter().eq(0..frames.len()));
    Ok(())
}

fn labels() -> Result<(), String> {
    let mut s = screen("native", 0, 0, 345, 450, 144, 8);
    let long: Vec<_> = ["年度项目进度", "与预算汇总报", "告最终修订版", ".txt"]
        .map(String::from)
        .into();
    s.labels[0] = long.clone();
    s.labels[2] = long.clone();
    let mixed = ["报告 A", "a\u{301}👨‍👩‍👧", "终版.txt"].map(String::from);
    s.labels[3] = mixed.to_vec();
    s.labels[4] = vec!["报告 B…".into()];
    let mut d = Desktop::new(vec![s])?;
    let f = d.frames();
    require!(
        f[0].bounds
            == Rect {
                left: 0,
                top: 0,
                right: 114,
                bottom: 127
            }
    );
    require!(f[0].lines == long[..2] && f[0].clipped);
    require!(f[3].lines == mixed[..2] && f[3].clipped);
    require!(f[4].lines == ["报告 B…"] && !f[4].clipped);
    click(&mut d, 3, PLAIN);
    let full = d.frames().pop().unwrap();
    require!(full.lines == mixed && !full.clipped);
    require!(f[0].label.left == 2 && f[0].label.right == 112);
    require!(f[1].bounds.bottom - f[1].bounds.top == 103);
    require!(d.center(d.cells[0]) == Point { x: 57, y: 38 });
    require!(d.hit(Point { x: 114, y: 0 }).is_none() && d.hit(Point { x: 1, y: 127 }).is_none());
    require!(f[0].checkbox.is_none());
    click(&mut d, 0, PLAIN);
    let expanded = d.frames().pop().unwrap();
    require!(expanded.id == 0 && expanded.bounds.bottom == 175 && expanded.lines == long);
    require!(expanded.focused && expanded.checkbox.is_some());
    require!(d.hit(Point { x: 57, y: 164 }) == Some(0));
    click(&mut d, 2, PLAIN);
    let last = d.frames().pop().unwrap();
    require!(last.lines == long && last.label.top < last.icon.top && last.bounds.bottom <= 450);
    let toggle = Point { x: 21, y: 2 };
    d.move_to(toggle);
    require!(
        d.frames()
            .iter()
            .any(|f| f.id == 0 && f.hot && f.checkbox.is_some())
    );
    d.down(toggle, PLAIN);
    d.up(toggle);
    require!(selected(&d) == [0, 2]);
    let mut no_boxes = d.grids[0].screen.clone();
    no_boxes.checkboxes = false;
    d.reflow(vec![no_boxes])?;
    d.move_to(toggle);
    require!(d.frames().iter().all(|f| f.checkbox.is_none()));
    d.down(toggle, PLAIN);
    d.up(toggle);
    require!(selected(&d) == [0]);
    Ok(())
}

fn selection() -> Result<(), String> {
    let mut d = Desktop::new(vec![screen("grid", 0, 0, 460, 450, 144, 9)])?;
    for (mods, expected) in [
        (PLAIN, &[1, 4][..]),
        (CTRL, &[0, 4]),
        (SHIFT, &[0, 1, 4]),
        (BOTH, &[0, 4]),
    ] {
        click(&mut d, 0, PLAIN);
        click(&mut d, 1, CTRL);
        d.down(Point { x: 20, y: 140 }, mods);
        d.move_to(Point { x: 210, y: 240 });
        require!(d.marquee().is_some() && selected(&d) == expected);
        d.move_to(Point { x: 210, y: 190 });
        d.up(Point { x: 210, y: 240 });
        require!(d.marquee().is_none() && selected(&d) == expected);
    }
    for (first, second, expected) in [(2, 3, 0..=5), (1, 4, 1..=4), (7, 2, 1..=8), (2, 0, 0..=2)] {
        click(&mut d, first, PLAIN);
        click(&mut d, second, SHIFT);
        require!(selected(&d).into_iter().eq(expected));
    }
    d.key(Key::Escape, PLAIN);
    d.key(Key::Right, PLAIN);
    d.key(Key::Down, SHIFT);
    require!(selected(&d) == [3, 4]);
    d.key(Key::Left, CTRL);
    d.key(Key::Space, CTRL);
    require!(selected(&d) == [1, 3, 4]);
    d.key(Key::Up, PLAIN);
    require!(selected(&d) == [0]);
    d.key(Key::All, CTRL);
    require!(selected(&d).len() == 9);
    d.down(Point { x: 410, y: 400 }, PLAIN);
    d.move_to(Point { x: 50, y: 100 });
    d.cancel();
    require!(selected(&d).len() == 9 && d.marquee().is_none());
    Ok(())
}

fn displays() -> Result<(), String> {
    let main = screen("right", 0, 40, 920, 640, 144, 15);
    let left = screen("left", -850, -120, 830, 620, 96, 15);
    let mut d = Desktop::new(vec![main.clone(), left.clone()])?;
    click(&mut d, 0, PLAIN);
    click(&mut d, 1, CTRL);
    click(&mut d, 4, CTRL);
    let shape = &[0, 1, 4];
    let before = d.cells.clone();
    let start = d.center(d.cells[0]);
    let end = Point { x: -22, y: 490 };
    d.down(start, PLAIN);
    d.move_to(end);
    let ghosts: Vec<_> = d.frames().into_iter().filter(|f| f.ghost).collect();
    require!(d.dragging() && ghosts.len() == 3 && d.cells == before);
    require!(ghosts.iter().all(|f| f.dpi == 96));
    let grip = ghosts[0].icon;
    require!(grip.left + (grip.right - grip.left) / 2 == end.x);
    require!(grip.left < -20 && grip.right > 0 && ghosts[2].icon.left > 0);
    require!(d.hit(d.center(d.cells[0])) == Some(0) && d.hit(end).is_none());
    d.move_to(Point { x: -850, y: -120 });
    require!(d.frames().iter().filter(|f| f.ghost).all(|f| {
        f.dpi == 96
            && f.bounds.left >= -850
            && f.bounds.top >= -120
            && f.bounds.right <= -20
            && f.bounds.bottom <= 500
    }));
    d.cancel();
    require!(!d.dragging() && d.cells == before);
    d.down(start, PLAIN);
    d.up(end);
    check_layout(&d, shape)?;
    let a = d.center(d.cells[0]);
    let b = d.center(d.cells[1]);
    let c = d.center(d.cells[4]);
    require!(a.x < 0 && a.x == b.x && a.y == c.y && b.y - a.y == 100 && c.x - a.x == 77);
    let moved = d.cells.clone();
    require!(
        d.reflow(vec![screen("too small", 0, 0, 100, 100, 144, 15)])
            .is_err()
    );
    require!(d.cells == moved && selected(&d) == shape);
    d.down(a, PLAIN);
    d.move_to(start);
    d.reflow(vec![left.clone(), main.clone()])?;
    require!(!d.dragging() && d.center(d.cells[0]) == a);
    check_layout(&d, shape)?;
    for (w, h, dpi) in [
        (1280, 720, 120),
        (800, 600, 144),
        (640, 480, 192),
        (1920, 1080, 96),
    ] {
        d.reflow(vec![screen("left", -w, -80, w, h, dpi, 15), main.clone()])?;
        check_layout(&d, shape)?;
        require!(
            d.frames()
                .iter()
                .any(|f| f.id == 0 && f.dpi == dpi && f.icon.left < 0)
        );
    }
    d.reflow(vec![main.clone()])?;
    check_layout(&d, shape)?;
    d.reflow(vec![main, left])?;
    check_layout(&d, shape)?;
    // Drop onto occupied cells; preserve the dragged L, move only displaced IDs.
    let dest = d.center(d.cells[6]);
    d.down(d.center(d.cells[0]), PLAIN);
    d.up(dest);
    check_layout(&d, shape)?;
    require!(d.center(d.cells[0]) == dest);
    Ok(())
}

fn mixed_selection() -> Result<(), String> {
    // Recreate the cross-drop fixture: a pair already on the left display,
    // then Ctrl-add the second-column item on the main display.
    let mut d = Desktop::new(vec![screen("main", 0, 0, 1200, 780, 144, 12)])?;
    d.reflow(vec![
        screen("main", 0, 0, 800, 628, 144, 12),
        screen("left", -460, -45, 460, 395, 96, 12),
    ])?;
    click(&mut d, 0, PLAIN);
    click(&mut d, 1, CTRL);
    d.down(d.center(d.cells[0]), PLAIN);
    d.up(Point { x: -300, y: 80 });
    click(&mut d, 6, CTRL);
    let start = d.center(d.cells[6]);
    let original = d.cells.clone();
    let group = &[0, 1, 6];
    require!(start == Point { x: 172, y: 188 });
    require!(d.center(d.cells[0]) == Point { x: -268, y: 80 });
    require!(d.center(d.cells[1]) == Point { x: -268, y: 180 });
    let shift = |dx| Point {
        x: start.x + dx,
        y: start.y,
    };
    // The 50 px case exceeds half of a 96 DPI cell but not half of the
    // grabbed 144 DPI cell. The whole preview follows the pointer; no
    // permanent move should occur on either screen.
    for dx in [10, 50, 0] {
        d.down(start, PLAIN);
        if dx == 0 {
            d.move_to(shift(-230));
            require!(d.frames().iter().filter(|f| f.ghost).all(|f| f.dpi == 96));
        }
        d.move_to(shift(dx));
        let ghosts: Vec<_> = d.frames().into_iter().filter(|f| f.ghost).collect();
        require!(
            ghosts.len() == 3
                && ghosts.iter().all(|f| {
                    let c = d.center(original[f.id]);
                    f.icon.left + (f.icon.right - f.icon.left) / 2 == c.x + dx
                        && f.icon.top + (f.icon.bottom - f.icon.top) / 2 == c.y
                })
        );
        d.up(shift(dx));
        require!(d.cells == original);
        check_layout(&d, group)?;
    }
    d.down(start, PLAIN);
    d.up(shift(115));
    check_layout(&d, group)?;
    require!(d.center(d.cells[0]) == Point { x: -191, y: 80 });
    require!(d.center(d.cells[1]) == Point { x: -191, y: 180 });
    require!(d.center(d.cells[6]) == shift(115));

    // Only the leading item crosses x=0. The two trailing items keep their
    // negative coordinates and vertical grid spacing, even at the work edge.
    click(&mut d, 2, PLAIN);
    d.down(d.center(d.cells[2]), PLAIN);
    d.up(Point { x: -114, y: 80 });
    for &id in group {
        click(&mut d, id, CTRL);
    }
    d.down(shift(115), PLAIN);
    d.up(shift(115 + 114));
    check_layout(&d, &[0, 1, 2, 6])?;
    require!(d.center(d.cells[0]) == Point { x: -114, y: 80 });
    require!(d.center(d.cells[1]) == Point { x: -114, y: 180 });
    require!(d.center(d.cells[2]) == Point { x: 57, y: 38 });
    require!(d.center(d.cells[6]) == shift(230));
    Ok(())
}

fn topology() -> Result<(), String> {
    let displays = |dpi| {
        vec![
            screen("primary", 0, 0, 1920, 1040, 96, 12),
            screen("left", -2560, -120, 2560, 1400, 120, 12),
            screen("above", 0, -2160, 3840, 2100, dpi, 12),
        ]
    };
    let mut d = Desktop::new(displays(144))?;
    click(&mut d, 0, PLAIN);
    click(&mut d, 1, CTRL);
    for dpi in [96, 120, 144, 168, 192] {
        d.reflow(displays(dpi))?;
        for (index, destination) in [
            (1, Point { x: -1800, y: -50 }),
            (2, Point { x: 1450, y: -1100 }),
            (0, Point { x: 950, y: 320 }),
        ] {
            let before = d.cells.clone();
            d.down(d.center(d.cells[0]), PLAIN);
            d.move_to(destination);
            let ghost = |d: &Desktop| {
                d.frames()
                    .into_iter()
                    .filter(|f| f.ghost)
                    .map(|f| (f.icon, f.dpi))
                    .collect::<Vec<_>>()
            };
            let expected = ghost(&d);
            require!(expected.len() == 2);
            let first = expected[0].0;
            require!(first.left + (first.right - first.left) / 2 == destination.x);
            require!(first.top + (first.bottom - first.top) / 2 == destination.y);
            // A foreign window temporarily owns hover: no commit or forbidden
            // state should survive leaving and returning to valid desktop.
            d.drop_feedback(None, true);
            require!(ghost(&d).is_empty() && d.cells == before && d.dragging());
            let target = d.center(d.cells[4]);
            d.drop_feedback(Some(target), true);
            require!(d.hot == Some(4) && ghost(&d).is_empty());
            d.drop_feedback(Some(destination), true);
            require!(ghost(&d) == expected);
            d.up(destination);
            check_layout(&d, &[0, 1])?;
            require!(d.cells[0].screen == index && d.cells[1].screen == index);
            let landed = d.center(d.cells[0]);
            let dx = landed.x - destination.x;
            let dy = landed.y - destination.y;
            let pitch = metrics(expected[0].1);
            require!(dx.abs() <= pitch.step_x / 2 && dy.abs() <= pitch.step_y / 2);
            for (i, (icon, scale)) in expected.into_iter().enumerate() {
                let frame = d.frame(i, d.cells[i], false);
                require!(frame.dpi == scale && d.cells[i].dx == 0 && d.cells[i].dy == 0);
                require!(frame.icon.left == icon.left + dx && frame.icon.top == icon.top + dy);
                require!(
                    frame.icon.right == icon.right + dx && frame.icon.bottom == icon.bottom + dy
                );
            }
        }
        let prior = d.cells.clone();
        d.down(d.center(d.cells[0]), PLAIN);
        d.move_to(Point { x: 150, y: -2100 });
        let smaller = screen("primary", 0, 0, 1280, 680, dpi, 12);
        d.reflow(vec![smaller])?;
        require!(!d.dragging() && prior.len() == d.cells.len());
        check_layout(&d, &[0, 1])?;
    }
    Ok(())
}

pub fn check_scenarios() -> Result<(), String> {
    labels()?;
    println!(
        "PASS model labels: 144 DPI 114x103/127/175, focus, checkbox, topmost hit, intact graphemes"
    );
    selection()?;
    println!("PASS model selection: click, Ctrl/Shift, four marquee modes, keyboard, cancel");
    displays()?;
    println!(
        "PASS model layout: 3-item drag 144->96, negative origins, 4 resizes, monitor removal/addition, occupied cells"
    );
    mixed_selection()?;
    println!(
        "PASS model mixed selection: same-cell ghost, return, 77/115 px translation, partial crossing"
    );
    topology()?;
    println!(
        "PASS simulated topology: 1080p / 2K left / 4K above, 96/120/144/168/192 DPI, leave/re-enter, target change, unplug in flight"
    );
    Ok(())
}

#[test]
fn keyboard_uses_visible_positions_after_arrangement_not_source_ids() {
    let mut d = Desktop::new(vec![
        screen("primary", 0, 0, 230, 310, 144, 8),
        screen("left", -700, -125, 680, 600, 96, 8),
    ])
    .unwrap();
    d.arrange(&[7, 6, 5, 4, 3, 2, 1, 0]).unwrap();
    d.key(Key::Home, PLAIN);
    assert_eq!(d.focus(), Some(7));
    d.key(Key::End, CTRL);
    assert_eq!(d.focus(), Some(0));
    assert_eq!(selected(&d), [7]);
    d.key(Key::End, SHIFT);
    assert_eq!(d.selection().count(), 8);
    d.key(Key::Home, SHIFT);
    assert_eq!(selected(&d), [7]);
    d.key(Key::Down, CTRL);
    d.key(Key::Space, CTRL);
    assert_eq!(selected(&d), [6, 7]);
    d.key(Key::Space, CTRL);
    assert_eq!(selected(&d), [7]);
    d.apply(LayoutAction::Visible).unwrap();
    for key in [Key::Home, Key::End, Key::Space, Key::All] {
        d.key(key, PLAIN);
    }
    assert_eq!(d.focus(), None);
    assert_eq!(d.selection().count(), 0);
    assert!(d.visible_indices().is_empty());
}

#[test]
fn arrange_preserves_monitor_focus_selection_and_hit() {
    let mut d = Desktop::new(vec![
        screen("primary", 0, 0, 230, 310, 144, 8),
        screen("other", -700, -125, 680, 600, 96, 8),
    ])
    .unwrap();
    click(&mut d, 1, PLAIN);
    click(&mut d, 6, CTRL);
    let before = d.cells.clone();
    assert!(d.arrange(&[0; 8]).is_err());
    assert_eq!(before, d.cells);
    d.arrange(&[7, 6, 5, 4, 3, 2, 1, 0]).unwrap();
    assert_ne!(before, d.cells);
    assert!(
        before
            .iter()
            .zip(&d.cells)
            .all(|(a, b)| a.screen == b.screen)
    );
    assert_eq!(d.focus, Some(6));
    check_layout(&d, &[1, 6]).unwrap();
}

#[test]
fn shared_scenarios() {
    check_scenarios().unwrap();
}

#[test]
fn rescan_maps_identity_before_filling_empty_slots() {
    let make = |n| Desktop::new(vec![screen("main", 0, 0, 460, 450, 144, n)]).unwrap();
    let mut d = make(4);
    click(&mut d, 0, PLAIN);
    click(&mut d, 3, CTRL);
    let cells = d.cells.clone();
    let before = d.frames();
    assert!(d.replace(make(2), &[Some(1), Some(1)]).is_err());
    assert!(d.replace(make(1), &[Some(4)]).is_err());
    assert_eq!(d.frames(), before);
    d.replace(make(5), &[None, Some(3), None, Some(0), Some(2)])
        .unwrap();
    assert_eq!((d.cells[1], d.cells[3]), (cells[3], cells[0]));
    assert_eq!(d.focus, Some(1));
    check_layout(&d, &[1, 3]).unwrap();
    let p = d.center(d.cells[3]);
    d.right_down(p);
    d.cancel();
    assert_eq!(d.focus, Some(3));
    check_layout(&d, &[1, 3]).unwrap();
}

#[test]
fn invalid_reflow_preserves_input() {
    let s = screen("main", 0, 0, 460, 450, 144, 4);
    let mut d = Desktop::new(vec![s.clone()]).unwrap();
    d.down(Point { x: 50, y: 25 }, PLAIN);
    d.move_to(Point { x: 210, y: 100 });
    let before = d.frames();
    for bad in [
        vec![],
        vec![s.clone(), s],
        vec![screen("less", 0, 0, 460, 450, 144, 2)],
    ] {
        assert!(d.reflow(bad).is_err());
        assert_eq!(d.frames(), before);
    }
}
