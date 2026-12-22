use super::*;

fn aligned(d: &Desktop) {
    let mut slots: BTreeSet<_> = d.grid_centers().map(|p| (p.x, p.y)).collect();
    for (id, c) in d.cells.iter().enumerate() {
        assert_eq!((c.dx, c.dy), (0, 0));
        let p = d.icon_frame(id).icon.middle();
        assert!(slots.remove(&(p.x, p.y)), "id={id}, center={p:?}");
        assert_eq!(d.hit(p), Some(id));
    }
}

#[test]
fn capture_is_exact_then_first_frame_archive_relist_and_drag_share_slots() -> Result<(), String> {
    // The earlier entry is off-grid and competes for an exact resident's slot.
    let points = [
        point(173, 163),
        point(135, 157),
        point(20, 7),
        point(20, 307),
    ];
    let launch = || import(native(points.map(Some).into(), true, false), vec![panel(4)]);
    let mut d = launch();
    for (id, p) in points.into_iter().enumerate() {
        let r = d.icon_frame(id).icon;
        assert_eq!((r.left, r.top), (p.x, p.y));
    }
    let old = codec::decode_archive(&codec::encode(&d.archive_layout()?, 1)?)?;
    assert!(d.align_grid()?);
    assert!(!d.align_grid()?);
    assert!(!d.can_apply(Undo));
    assert_eq!(d.revision(), 0);
    aligned(&d);
    exact(&d, 1, points[1]);
    exact(&d, 0, point(250, 157));
    let first = d.frames();
    let mut restored = launch();
    restored.restore_archive_with_spacing(&old, None, None)?;
    assert_eq!(restored.frames(), first);
    let mapping = [Some(3), Some(2), Some(1), Some(0)];
    let mut rows = items(4);
    rows.reverse();
    rows[3].name = "a much longer name".repeat(10);
    let mut next = d.relisted(rows, &mapping)?;
    let mut changed = panel(4);
    changed.labels[3] = vec!["long".into(); 4];
    next.reflow(vec![changed])?;
    d.replace(next, &mapping)?;
    aligned(&d);
    exact(&d, 3, point(250, 157));
    let before = d.icon_frame(3).icon;
    drag(&mut d, 3, point(298, 198));
    assert_eq!(d.icon_frame(3).icon, before);
    assert!(!d.can_apply(Undo));
    // Displace the formerly off-grid resident, then verify its new home.
    drag(&mut d, 0, before.middle());
    exact(&d, 3, points[3]);
    d.reflow(vec![panel(4)])?;
    exact(&d, 3, points[3]);
    d.apply(Undo)?;
    drag(&mut d, 3, point(399, 196));
    exact(&d, 3, point(365, 157));
    d.reflow(vec![panel(4)])?;
    exact(&d, 3, point(365, 157));
    Ok(())
}

#[test]
fn custom_dip_pitch_keeps_measured_hit_boxes_and_reprojects_at_each_dpi() -> Result<(), String> {
    let points = [
        point(20, 7),
        point(135, 7),
        point(20, 157),
        point(-780, -143),
        point(-665, -143),
        point(-780, 7),
    ];
    let panels = || vec![panel(6), second(6)];
    let launch = || import(native(points.map(Some).into(), true, false), panels());
    let mut d = launch();
    d.align_grid()?;
    let original = d.frames();
    let pitch = Some((128, 144));
    assert!(d.set_grid_spacing(pitch)?);
    assert!(!d.set_grid_spacing(pitch)?);
    assert_eq!(d.grid_spacing(), pitch);
    aligned(&d);
    let delta = |d: &Desktop, i| {
        let p = |id| d.icon_frame(id).icon.middle();
        (p(i + 1).x - p(i).x, p(i + 2).y - p(i).y)
    };
    assert_eq!(delta(&d, 0), (192, 216));
    assert_eq!(delta(&d, 3), (128, 144));
    assert_eq!(d.icon_frame(0), original[0]);
    assert_eq!(d.hit(point(157, 46)), None);
    let custom = d.frames();
    let archive = codec::decode_archive(&codec::encode(&d.archive_layout()?, 1)?)?;
    let mut next = launch();
    next.restore_archive_with_spacing(&archive, None, pitch)?;
    assert_eq!(next.frames(), custom);
    let mut scaled = panel(6);
    scaled.physical_dpi = 192;
    scaled.dpi = 192;
    d.reflow(vec![second(6), scaled])?;
    assert_eq!(delta(&d, 0), (256, 288));
    assert_eq!(delta(&d, 3), (128, 144));
    aligned(&d);
    d.apply(Undo)?;
    assert_eq!(d.grid_spacing(), None);
    aligned(&d);
    d.apply(Redo)?;
    assert_eq!(delta(&d, 0), (256, 288));
    d.reflow(panels())?;
    assert_eq!(d.frames(), custom);
    d.set_grid_spacing(None)?;
    assert_eq!(d.frames(), original);
    Ok(())
}

#[test]
fn free_positions_survive_dormant_spacing_toggle_rescan_and_undo() -> Result<(), String> {
    let points = [point(20, 7), point(135, 7), point(392, 319)];
    let mut d = import(
        native(points.map(Some).into(), false, false),
        vec![panel(3)],
    );
    assert!(!d.align_grid()?);
    let free = d.frames();
    d.set_grid_spacing(Some((96, 112)))?;
    assert_eq!(d.frames(), free);
    d.reflow(vec![panel(3)])?;
    assert_eq!(d.frames(), free);
    d.apply(Grid)?;
    aligned(&d);
    let snapped = d.frames();
    d.apply(Undo)?;
    assert_eq!(d.frames(), free);
    d.apply(Redo)?;
    assert_eq!(d.frames(), snapped);
    d.apply(Grid)?;
    d.set_grid_spacing(None)?;
    d.reflow(vec![panel(3)])?;
    assert_eq!(d.frames(), snapped);
    Ok(())
}

#[test]
fn spacing_and_size_are_atomic_and_one_history_entry() -> Result<(), String> {
    let panel = || screen("main", 0, 0, 230, 205, 144, 2);
    let mut d = import(native(vec![None; 2], true, false), vec![panel()]);
    d.align_grid()?;
    let system = d.frames();
    let archive = d.archive_layout()?;
    assert!(d.set_grid_spacing(Some((256, 256))).is_err());
    for bad in [(47, 80), (80, 257)] {
        assert!(d.set_grid_spacing(Some(bad)).is_err());
        assert!(
            d.restore_archive_with_spacing(&archive, None, Some(bad))
                .is_err()
        );
        assert_eq!(d.frames(), system);
        assert_eq!(d.grid_spacing(), None);
        assert_eq!(d.revision(), 0);
        assert!(!d.can_apply(Undo));
    }
    let spacing = Some((104, 84));
    assert!(d.set_grid_spacing(spacing).is_err());
    d.set_icon_layout(Some(IconSize::Small), spacing)?;
    aligned(&d);
    let custom = d.frames();
    assert_eq!(d.revision(), 1);
    assert!(!d.can_apply(Size(IconSize::Large)));
    assert!(d.set_icon_size(None).is_err());
    assert_eq!(d.frames(), custom);
    d.apply(Undo)?;
    assert_eq!(d.grid_spacing(), None);
    assert_eq!(d.icon_size(), None);
    assert_eq!(d.frames(), system);
    d.apply(Redo)?;
    assert_eq!(d.grid_spacing(), spacing);
    assert_eq!(d.frames(), custom);
    d.apply(Reset)?;
    assert_eq!(d.grid_spacing(), None);
    d.apply(Undo)?;
    assert_eq!(d.frames(), custom);
    Ok(())
}

#[test]
fn dense_import_keeps_every_pixel_until_there_is_room() -> Result<(), String> {
    let points = [point(0, 7), point(77, 7), point(154, 7)];
    let tiny = || screen("main", 0, 0, 230, 143, 144, 3);
    for grid in [true, false] {
        let mut d = import(native(points.map(Some).into(), grid, false), vec![tiny()]);
        let import = d.frames();
        assert!(!d.align_grid()?);
        assert_eq!(d.frames(), import);
        d.reflow(vec![tiny()])?;
        assert_eq!(d.frames(), import);
        d.reflow(vec![panel(3)])?;
        if grid {
            aligned(&d);
        } else {
            assert_eq!(d.frames(), import);
        }
    }
    Ok(())
}

#[test]
fn disabling_a_compact_grid_keeps_dense_explicit_size_across_restart() -> Result<(), String> {
    let small = || screen("main", 0, 0, 215, 235, 144, 4);
    let launch = || import(native(vec![None; 4], true, false), vec![small()]);
    let mut d = launch();
    let size = Some(IconSize::Large);
    let spacing = Some((48, 48));
    d.set_icon_layout(size, spacing)?;
    let positions = |d: &Desktop| d.frames().into_iter().map(|f| f.icon).collect::<Vec<_>>();
    let placed = positions(&d);
    d.apply(Grid)?;
    assert!(d.grid_centers().count() < 4);
    assert_eq!(positions(&d), placed);
    d.reflow(vec![small()])?;
    assert_eq!(positions(&d), placed);
    let mut next = launch();
    next.restore_archive_with_spacing(&d.archive_layout()?, size, spacing)?;
    assert_eq!(positions(&next), placed);
    next.apply(Grid)?;
    aligned(&next);
    assert_eq!(positions(&next), placed);
    Ok(())
}

#[test]
fn generated_preview_uses_the_same_pitch_and_undo_units() -> Result<(), String> {
    let mut d = listed(items(4), vec![panel(4)], None);
    let original = d.frames();
    assert!(!d.align_grid()?);
    d.set_grid_spacing(Some((112, 120)))?;
    let first = d.icon_frame(0).icon.middle();
    assert_eq!(d.icon_frame(1).icon.middle().y - first.y, 180);
    drag(&mut d, 2, point(first.x + 169, first.y + 2));
    assert_eq!(d.icon_frame(2).icon.middle().x - first.x, 168);
    aligned(&d);
    d.apply(Undo)?;
    d.apply(Undo)?;
    assert_eq!(d.grid_spacing(), None);
    assert!(!d.can_apply(Undo));
    // The dragged item remains selected and is painted last.
    for frame in original {
        assert_eq!(d.icon_frame(frame.id).icon, frame.icon);
    }
    Ok(())
}

#[test]
fn compact_requests_protect_images_and_auto_keeps_explorer_sequence() -> Result<(), String> {
    let points = [point(20, 457), point(135, 7), point(20, 7), point(20, 307)];
    let mut d = import(native(points.map(Some).into(), true, true), vec![panel(4)]);
    d.align_grid()?;
    d.set_grid_spacing(Some((128, 200)))?;
    let mut order = [0, 1, 2, 3];
    order.sort_by_key(|&i| d.cells[i]);
    assert_eq!(order, [2, 3, 0, 1]);
    assert!(d.view().sort.is_none());
    d.set_icon_layout(Some(IconSize::Large), Some((48, 48)))?;
    aligned(&d);
    assert_eq!(d.grid_spacing(), Some((48, 48)));
    let frames = d.frames();
    for (i, f) in frames.iter().enumerate() {
        assert_eq!(f.image_size, 96);
        assert!(!f.lines.is_empty());
        assert!(frames[..i].iter().all(|g| !f.bounds.overlaps(g.bounds)));
    }
    Ok(())
}

const WIDE: Option<(u16, u16)> = Some((256, 256));

fn full_screen(n: usize) -> Screen {
    screen("main", 0, 0, 2560, 1394, 144, n)
}

#[test]
fn extra_icon_uses_system_pitch_and_removal_recovers_the_requested_pitch() -> Result<(), String> {
    let launch = |n| import(native(vec![None; n], true, false), vec![full_screen(n)]);
    let mut d = launch(28);
    d.align_grid()?;
    d.set_grid_spacing(WIDE)?;
    assert_eq!(d.grid_centers().count(), 28);
    let original = d.frames();
    let relist = |d: &mut Desktop, n: usize| -> Result<(), String> {
        let map: Vec<_> = (0..n).map(|i| (i < d.cells.len()).then_some(i)).collect();
        let mut next = d.relisted(items(n as u8), &map)?;
        next.reflow(vec![full_screen(n)])?;
        d.replace(next, &map)
    };
    relist(&mut d, 29)?;
    assert_eq!(d.grid_spacing(), WIDE);
    assert_eq!(d.grid_centers().count(), 198);
    aligned(&d);
    let fallback = d.frames();
    assert!(d.set_grid_spacing(Some((255, 256))).is_err());
    assert_eq!(d.frames(), fallback);

    let mut restart = launch(29);
    assert!(restart.set_icon_layout(None, WIDE).is_err());
    restart.restore_icon_layout(None, WIDE)?;
    restart.align_grid()?;
    assert_eq!(restart.grid_spacing(), WIDE);
    assert_eq!(restart.frames(), fallback);
    let archived = codec::decode_archive(&codec::encode(&d.archive_layout()?, 1)?)?;
    restart.restore_archive_with_spacing(&archived, None, WIDE)?;
    assert_eq!(restart.frames(), fallback);
    restart.restore_display(d.display_positions()?, crate::shelf::Workspace::default())?;
    assert_eq!(restart.frames(), fallback);
    assert_eq!(restart.grid_spacing(), WIDE);
    relist(&mut d, 28)?;
    assert_eq!(d.grid_centers().count(), 28);
    assert_eq!(d.frames(), original);
    Ok(())
}

#[test]
fn smaller_display_fallback_survives_history_auto_and_zoom_then_recovers() -> Result<(), String> {
    let mut d = import(native(vec![None; 28], true, false), vec![full_screen(28)]);
    d.align_grid()?;
    d.set_grid_spacing(WIDE)?;
    d.reflow(vec![screen("main", 0, 0, 1280, 800, 144, 28)])?;
    assert_eq!(d.grid_spacing(), WIDE);
    assert_eq!(d.grid_centers().count(), 55);
    aligned(&d);
    d.apply(Undo)?;
    assert_eq!(d.grid_spacing(), None);
    d.apply(Redo)?;
    assert_eq!(d.grid_spacing(), WIDE);
    d.apply(Auto)?;
    d.set_icon_size(Some(IconSize::Large))?;
    aligned(&d);
    d.set_icon_size(None)?;
    d.apply(Auto)?;
    aligned(&d);
    let before = d.frames();
    assert!(matches!(
        d.reflow(vec![screen("main", 0, 0, 115, 150, 144, 28)]),
        Err(ReflowError::Capacity {
            needed: 28,
            available: 1
        })
    ));
    assert_eq!(d.frames(), before);
    d.reflow(vec![full_screen(28)])?;
    assert_eq!(d.grid_spacing(), WIDE);
    assert_eq!(d.grid_centers().count(), 28);
    aligned(&d);
    Ok(())
}

#[test]
fn restore_rejects_a_request_when_even_system_capacity_is_exhausted() -> Result<(), String> {
    let points = [point(0, 7), point(77, 7), point(154, 7)];
    let mut d = import(
        native(points.map(Some).into(), true, false),
        vec![screen("main", 0, 0, 230, 143, 144, 3)],
    );
    let before = d.frames();
    assert!(d.restore_icon_layout(None, WIDE).is_err());
    let archive = d.archive_layout()?;
    assert!(
        d.restore_archive_with_spacing(&archive, None, WIDE)
            .is_err()
    );
    assert_eq!(d.frames(), before);
    assert_eq!(d.grid_spacing(), None);
    assert!(!d.can_apply(Undo));
    Ok(())
}

#[test]
fn free_zoom_does_not_restore_colliding_preferences_on_refresh() -> Result<(), String> {
    let points = [point(20, 7), point(99, 7)];
    let mut d = import(
        native(points.map(Some).into(), false, false),
        vec![panel(2)],
    );
    d.align_grid()?;
    d.set_icon_size(Some(IconSize::Large))?;
    let zoom = check_images(&d, 96, std::iter::repeat_n(panel(2).work, 2));
    d.reflow(vec![panel(2)])?;
    assert_eq!(
        check_images(&d, 96, std::iter::repeat_n(panel(2).work, 2)),
        zoom
    );
    let map = [Some(1), Some(0)];
    let mut next = d.relisted(vec![row(1, "second"), row(0, "first")], &map)?;
    next.reflow(vec![panel(2)])?;
    d.replace(next, &map)?;
    assert_eq!(d.icon_frame(0).icon, zoom[1]);
    assert_eq!(d.icon_frame(1).icon, zoom[0]);
    d.set_icon_size(None)?;
    exact(&d, 0, points[1]);
    exact(&d, 1, points[0]);
    Ok(())
}

#[test]
fn free_preview_combined_resize_preserves_clear_items_and_moves_only_conflicts()
-> Result<(), String> {
    let mut d = listed(items(4), vec![panel(4)], None);
    d.set_icon_layout(Some(IconSize::Small), Some((48, 48)))?;
    d.apply(Grid)?;
    drag(&mut d, 2, point(523, 283));
    drag(&mut d, 3, point(873, 593));
    d.leave();
    let original = d.frames();
    let clear = d.icon_frame(2).icon;
    d.set_icon_layout(Some(IconSize::Large), Some((96, 112)))?;
    nonoverlap(&d);
    let kept = d.icon_frame(2).icon;
    assert_eq!((kept.left, kept.top), (clear.left, clear.top));
    let after = d.frames();
    d.apply(Undo)?;
    assert_eq!(d.frames(), original);
    d.apply(Redo)?;
    assert_eq!(d.frames(), after);
    d.reflow(vec![panel(4)])?;
    nonoverlap(&d);
    assert_eq!(d.frames(), after);
    Ok(())
}
