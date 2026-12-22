use super::*;
use crate::shelf::{codec, edit::NumberField};

fn displays() -> [Monitor; 2] {
    [(144, 1394), (96, 1410)].map(|(dpi, height)| Monitor {
        dpi,
        id: "main".into(),
        work: rect(0, 0, 2560, height),
    })
}

#[test]
fn edit_and_detach_start_at_the_live_grip_and_never_commit_a_read() -> AppResult<()> {
    use crate::{
        model::Desktop,
        shelf::{Command, Journal},
    };
    let [large, normal] = displays();
    let mut ws = Workspace::default();
    let grid = ws.create(
        Layout::Grid,
        "工作",
        Placement {
            width: 719,
            height: 418,
            ..placement(618, 122)
        },
    )?;
    let tab = ws.add_tab(grid, "二")?;
    let mut d = Desktop::default();
    d.install_board(ws, &[large], false);
    d.board.reflow(std::slice::from_ref(&normal));
    let original = d.board.workspace().clone();
    let panel = original.panel(grid).unwrap();
    assert_eq!(
        (NumberField::X.get(panel), NumberField::Y.get(panel)),
        (1107, 293)
    );
    let revision = d.board.revision();
    for (field, n, want) in [
        (NumberField::Width, 720, rect(1107, 293, 720, 418)),
        (NumberField::X, 1204, rect(1204, 293, 719, 418)),
        (NumberField::Y, 347, rect(1107, 347, 719, 418)),
    ] {
        let mut preview = d.clone();
        let mut draft = original.clone();
        field.set(&mut draft, grid, n)?;
        preview.set_workspace(draft);
        assert_eq!(frame(&preview.board, grid).bounds, want);
    }
    let mut unchanged = original.clone();
    NumberField::X.set(&mut unchanged, grid, 1107)?;
    assert!(unchanged.same_record(d.board.workspace()));
    assert_eq!(d.board.revision(), revision);
    Journal::default().apply(
        &mut d,
        &[normal],
        Command::Detach(tab),
        &[],
        Point::default(),
        |_| Ok(()),
    )?;
    assert_eq!(
        d.board.frames().last().unwrap().bounds,
        rect(1147, 253, 719, 418)
    );
    Ok(())
}

#[test]
fn projected_auto_fold_opens_under_the_pointer() -> AppResult<()> {
    let [large, normal] = displays();
    let mut ws = Workspace::default();
    let grid = ws.create(
        Layout::Grid,
        "工作",
        Placement {
            width: 719,
            height: 418,
            ..placement(618, 122)
        },
    )?;
    ws.panel_mut(grid).unwrap().style.auto_collapse = true;
    let mut b = Board::new(ws, &[], &[large], true);
    b.reflow(&[normal]);
    let open = frame(&b, grid).bounds;
    b.tick(Duration::from_secs(1));
    b.tick(Duration::from_secs(1));
    assert!(frame(&b, grid).collapsed);
    let grip = frame(&b, grid).grip;
    assert_eq!((grip.left, grip.top), (open.left, open.top));
    let p = center(grip);
    b.move_to(p);
    b.tick(Duration::from_secs(1));
    assert_eq!(frame(&b, grid).bounds, open);
    assert_eq!(b.hit(p).unwrap().panel, grid);
    b.move_to(Point { x: p.x + 1, ..p });
    b.tick(Duration::from_secs(1));
    assert!(!frame(&b, grid).collapsed);
    assert_eq!(b.revision(), 0);
    Ok(())
}

#[test]
fn free_box_and_dock_roundtrip_via_other_dpis_and_a_saved_workspace() -> AppResult<()> {
    let [large, normal] = displays();
    let mut ws = Workspace::default();
    let grid = ws.create(
        Layout::Grid,
        "工作",
        Placement {
            width: 719,
            height: 418,
            ..placement(618, 122)
        },
    )?;
    let dock = ws.create(
        Layout::Dock,
        "常用",
        Placement {
            width: 556,
            height: 117,
            ..placement(533, 772)
        },
    )?;
    let style = &mut ws.panel_mut(dock).unwrap().style;
    style.edge = Edge::Free;
    style.fit_content = false;
    style.delay_ms = 60_000;
    style.lens_lift = 31;
    let legacy = codec::encode(&ws)?;
    assert!(legacy.starts_with(b"IconLayer shelf 3\n"));
    let mut relabelled = legacy.clone();
    relabelled[b"IconLayer shelf ".len()] = b'4';
    let body = relabelled.len() - 4;
    let checksum = crc32fast::hash(&relabelled[..body]);
    relabelled[body..].copy_from_slice(&checksum.to_le_bytes());
    assert!(codec::decode(&relabelled).is_err());
    let mut b = Board::new(
        codec::decode(&legacy)?,
        &[],
        std::slice::from_ref(&large),
        false,
    );
    assert_eq!(frame(&b, grid).bounds, rect(927, 183, 1079, 627));
    assert_eq!(frame(&b, dock).bounds, rect(800, 1158, 834, 176));
    let original = b.frames().to_vec();
    for _ in 0..8 {
        for dpi in [120, 192, 96] {
            b.reflow(&[Monitor {
                dpi,
                ..normal.clone()
            }]);
        }
        assert_eq!(frame(&b, grid).bounds, rect(1107, 293, 719, 418));
        assert_eq!(frame(&b, dock).bounds, rect(939, 1253, 556, 117));
        for x in [632, 747] {
            assert!(b.hit(Point { x, y: 485 }).is_none());
        }
        let encoded = codec::encode(b.workspace())?;
        assert!(encoded.starts_with(b"IconLayer shelf 4\n"));
        assert!(encoded.len() <= legacy.len());
        let saved = codec::decode(&encoded)?;
        assert!(b.workspace().same_record(&saved));
        b = Board::new(saved, &[], std::slice::from_ref(&normal), false);
        assert_eq!(frame(&b, dock).bounds, rect(939, 1253, 556, 117));
        b.reflow(std::slice::from_ref(&large));
        assert_eq!(b.frames(), original);
        assert_eq!(b.revision(), 0);
        assert_eq!(b.workspace(), &ws);
    }
    Ok(())
}

#[test]
fn preferred_monitor_fitted_dock_and_pinned_edges_follow_work_areas() -> AppResult<()> {
    let [mut main, left] = screens();
    let mut ws = Workspace::default();
    let id = ws.create(
        Layout::Dock,
        "应用",
        Placement {
            width: 720,
            ..placement(390, 175)
        },
    )?;
    let items = items(3);
    ws.move_items(&items, &[0, 1, 2], Some(ws.panel(id).unwrap().active), 0)?;
    let corner = ws.create(
        Layout::List,
        "左",
        Placement {
            screen: left.id.clone(),
            ..placement(958, 750)
        },
    )?;
    let mut b = Board::new(ws, &items, &screens(), false);
    let initial = b.frames().to_vec();
    let center_x = center(initial[0].bounds).x;
    main.work = rect(110, 50, 1920, 1080);
    main.dpi = 96;
    b.reflow(&[left.clone(), main.clone()]);
    let dock = frame(&b, id);
    assert_eq!(dock.bounds.bottom, main.work.bottom - 8);
    assert!((center(dock.bounds).x - 110).abs_diff(center_x * 1920 / 1440) <= 1);
    assert_eq!(
        b.hit(center(b.slot(2).unwrap().icon)).unwrap().part,
        Part::Item(2)
    );
    assert_eq!(frame(&b, corner).bounds, initial[1].bounds);
    b.reflow(std::slice::from_ref(&main));
    assert!(main.work.contains(center(frame(&b, corner).bounds)));
    let mut wider = left.clone();
    wider.work = rect(-1920, -150, 1920, 1200);
    wider.dpi = 144;
    b.reflow(&[main, wider.clone()]);
    let list = frame(&b, corner);
    assert_eq!(list.bounds.right, wider.work.right - 33);
    assert_eq!(list.bounds.bottom, wider.work.bottom - 51);
    b.reflow(&screens());
    assert_eq!(b.frames(), initial);
    assert_eq!(b.revision(), 0);
    Ok(())
}

#[test]
fn drag_resize_and_conversion_keep_independent_references_after_a_dpi_change() -> AppResult<()> {
    let [large, normal] = displays();
    let mut ws = Workspace::default();
    let id = add(&mut ws, 510);
    let mut b = Board::new(ws, &[], std::slice::from_ref(&large), false);
    b.reflow(std::slice::from_ref(&normal));
    let rest = frame(&b, id).bounds;
    let grip = center(frame(&b, id).grip);
    assert!(b.down(grip));
    b.up(Point {
        x: grip.x + 31,
        y: grip.y + 103,
    })?;
    let moved = geometry::shift(rest, 31, 103);
    assert_eq!(frame(&b, id).bounds, moved);
    let handle = Point {
        x: moved.right - 1,
        y: center(moved).y,
    };
    assert!(b.down(handle));
    b.up(Point {
        x: handle.x + 77,
        ..handle
    })?;
    let grid = Rect {
        right: moved.right + 77,
        ..moved
    };
    assert_eq!(frame(&b, id).bounds, grid);
    let mut ws = b.workspace().clone();
    ws.convert(id, Layout::Dock)?;
    b.replace(ws, &[]);
    b.reflow(std::slice::from_ref(&large));
    let mut edited = b.workspace().clone();
    NumberField::X.set(&mut edited, id, 300)?;
    b.replace(edited, &[]);
    assert_eq!(frame(&b, id).bounds.left, 450);
    let bytes = codec::encode(b.workspace())?;
    let mut loaded = codec::decode(&bytes)?;
    loaded.convert(id, Layout::Grid)?;
    let mut b = Board::new(loaded, &[], &[normal], false);
    assert_eq!(frame(&b, id).bounds, grid);
    b.reflow(&[large]);
    let projected = frame(&b, id).bounds;
    assert!(center(projected).x.abs_diff(center(grid).x) <= 1);
    assert_eq!(w(projected), 566);
    Ok(())
}
