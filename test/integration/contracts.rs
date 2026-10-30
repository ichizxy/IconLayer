use desktop_organizer::{
    application::box_session::BoxSession,
    domain::layout::{BoxLayout, Monitor, Rect},
    ui::box_view::{BoxView, Hit},
};

#[test]
fn shift_selection_keeps_anchor_and_ctrl_shift_adds_without_losing_existing_items() {
    let mut app = BoxSession::default();
    app.select(5, false);
    app.select_range(8, false);
    assert_eq!(app.selected, vec![5, 6, 7, 8]);
    app.select_range(3, false);
    assert_eq!(app.selected, vec![3, 4, 5]);
    assert_eq!(app.selection_anchor, Some(5));
    app.select(10, true);
    app.select_range(12, true);
    assert_eq!(app.selected, vec![3, 4, 5, 10, 11, 12]);
    app.select(10, true);
    assert_eq!(app.selected, vec![3, 4, 5, 11, 12]);
    assert_eq!(app.selection_anchor, Some(10));
    app.select_range(999, false);
    assert_eq!(app.selected, vec![3, 4, 5, 11, 12]);
}

#[test]
fn shift_without_anchor_starts_at_clicked_item_and_rebases_after_projection() {
    use desktop_organizer::{application::workspace::GroupProjection, domain::organizer::Config};
    let mut app = BoxSession::default();
    for (index, item) in app.items.iter_mut().enumerate() {
        item.target = std::path::PathBuf::from(format!("fixture-{index}")).into();
    }
    app.select_range(2, false);
    assert_eq!(app.selected, vec![2]);
    let mut items = app.items.clone();
    items.swap(2, 5);
    let projection = |items| GroupProjection {
        folders: Vec::new(),
        folder_parent: None,
        appearance: Default::default(),
        group: Config::default().groups[0].clone(),
        items,
        source_issues: Vec::new(),
        presentation: Default::default(),
        filenames: Default::default(),
        hidden_count: 0,
    };
    app.apply_projection(projection(items.clone()));
    assert_eq!(app.selection_anchor, Some(5));
    app.select_range(7, false);
    assert_eq!(app.selected, vec![5, 6, 7]);
    items.remove(5);
    app.apply_projection(projection(items));
    assert_eq!(app.selection_anchor, None);
    app.select_range(9, false);
    assert_eq!(app.selected, vec![9]);
}

#[test]
fn full_item_and_controls_remain_interactive_when_blank_passes() {
    let mut app = BoxSession::default();
    app.layout.pass_blank = true;
    let view = BoxView { scale: 1.0 };
    assert!(!view.interactive(&app, 8, 180));
    assert!(view.interactive(&app, 20, 50));
    assert!(view.interactive(&app, 300, 90));
    assert!(view.interactive(&app, 20, 20));
    assert!(view.interactive(&app, 418, 100));
    assert!(!view.interactive(&app, 0, 0));
    assert_eq!(view.hit(&app, 300, 90), Hit::Item(0));
    app.layout.opacity = 0;
    assert!(view.interactive(&app, 300, 90));
    app.layout.pass_blank = false;
    assert!(view.interactive(&app, 8, 180));
}

#[test]
fn dialog_dpi_roundtrips_keep_original_geometry_and_reachable_controls() {
    use desktop_organizer::ui::dialog_layout::DialogLayout;
    let mut dialog = DialogLayout::new([740, 500], 96);
    let button = [626, 447, 82, 30];
    for dpi in [96, 120, 144, 192, 288, 96, 144, 96] {
        dialog.change_dpi(dpi);
        dialog.resize([640, 360]);
        dialog.scroll_to(0, 0);
        dialog.scroll_to(1, 0);
        let full = dialog.control(button);
        dialog.reveal(full);
        let visible = dialog.control(button);
        assert!(visible.x >= 0 && visible.y >= 0);
        assert!(visible.x + visible.width <= dialog.client[0]);
        assert!(visible.y + visible.height <= dialog.client[1]);
        dialog.resize(dialog.extent());
        assert_eq!(dialog.offset, [0, 0]);
    }
    assert_eq!(
        dialog.control(button),
        Rect {
            x: 626,
            y: 447,
            width: 82,
            height: 30
        }
    );
}

#[test]
fn dialog_scroll_clamps_and_focus_reveals_both_ends_without_moving_content() {
    use desktop_organizer::ui::dialog_layout::DialogLayout;
    let mut dialog = DialogLayout::new([560, 455], 144);
    dialog.resize([420, 240]);
    dialog.scroll_to(0, i32::MAX);
    dialog.scroll_to(1, i32::MAX);
    assert_eq!(dialog.offset, [420, 443]);
    assert!(dialog.reveal(Rect {
        x: 30,
        y: 27,
        width: 400,
        height: 42
    }));
    assert_eq!(dialog.offset, [30, 27]);
    assert!(!dialog.reveal(Rect {
        x: 30,
        y: 27,
        width: 400,
        height: 42
    }));
    dialog.resize([1000, 1000]);
    assert_eq!(dialog.offset, [0, 0]);
}

#[test]
fn collapse_releases_old_content_and_preserves_expanded_height() {
    let mut app = BoxSession::default();
    let view = BoxView { scale: 1.5 };
    let height = app.layout.rect.height;
    app.layout.collapsed = true;
    assert_eq!(view.height(&app), 60);
    assert_eq!(view.hit(&app, 20, 100), Hit::Outside);
    app.layout.collapsed = false;
    assert_eq!(view.height(&app), height);
}

#[test]
fn wheel_animates_continuously_and_handles_fractional_retarget_reverse_and_boundaries() {
    use desktop_organizer::ui::scroll::SmoothScroll;
    use std::time::Duration;
    let mut wheel = SmoothScroll::default();
    assert!(wheel.wheel(0.0, 10.0, -120));
    let first = wheel.advance(Duration::from_millis(30)).unwrap();
    assert!(first > 0.0 && first < 1.0);
    assert!(wheel.wheel(first, 10.0, -30));
    let second = wheel.advance(Duration::from_millis(30)).unwrap();
    assert!(second > first && second < 1.25);
    assert_eq!(wheel.advance(Duration::from_secs(1)), Some(1.25));
    assert!(!wheel.active());
    assert_eq!(wheel.advance(Duration::from_secs(1)), None);
    wheel.wheel(1.25, 10.0, -240);
    let forward = wheel.advance(Duration::from_millis(30)).unwrap();
    wheel.wheel(forward, 10.0, 120);
    assert!(wheel.advance(Duration::from_millis(30)).unwrap() < forward);
    wheel.cancel();
    wheel.wheel(9.0, 10.0, i16::MIN);
    assert_eq!(wheel.advance(Duration::from_secs(1)), Some(10.0));
    wheel.wheel(1.0, 10.0, i16::MAX);
    assert_eq!(wheel.advance(Duration::from_secs(1)), Some(0.0));
    assert!(!wheel.wheel(0.0, 0.0, -120));
}

#[test]
fn fractional_rows_clip_to_viewport_and_input_spans_match_every_sampled_pixel() {
    let mut app = BoxSession::default();
    for scale in [1.0, 1.5, 2.0] {
        let view = BoxView { scale };
        for fraction in [0.0, 0.25, 0.875] {
            app.set_scroll_position(2.0 + fraction);
            for pass in [false, true] {
                app.layout.pass_blank = pass;
                for y in (0..view.height(&app)).step_by(3) {
                    let spans = view.interactive_spans(&app, y);
                    for x in 0..app.layout.rect.width {
                        assert_eq!(
                            spans.iter().any(|(l, r)| x >= *l && x < *r),
                            view.interactive(&app, x, y)
                        );
                    }
                }
            }
            let viewport = view.viewport(&app);
            for row in 0..view.rows(&app) {
                let item = view.item_rect(&app, row);
                if item.height > 0 {
                    assert!(item.y >= viewport.y);
                    assert!(item.y + item.height <= viewport.y + viewport.height);
                    assert_eq!(
                        view.hit(&app, item.x + 1, item.y),
                        Hit::Item(app.scroll + row)
                    );
                }
            }
            assert_eq!(view.hit(&app, view.px(20), view.px(20)), Hit::Title);
        }
        app.set_scroll_position(view.maximum_scroll(&app));
        let last = view.item_bounds(&app, app.items.len() - 1 - app.scroll);
        let viewport = view.viewport(&app);
        assert!((last.y + last.height - viewport.y - viewport.height).abs() <= 1);
    }
}

#[test]
fn removed_monitor_recovers_negative_and_far_offscreen_positions() {
    let monitor = Monitor {
        name: "current".into(),
        bounds: Rect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        },
        work: Rect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1040,
        },
        dpi: 96,
        primary: true,
    };
    let mut layout = BoxLayout::default();
    layout.rect.x = 9000;
    layout.rect.y = -9000;
    layout.recover(std::slice::from_ref(&monitor));
    assert!(monitor.work.contains(layout.rect.x, layout.rect.y));
    assert!(monitor.work.contains(
        layout.rect.x + layout.rect.width - 1,
        layout.rect.y + layout.rect.height - 1
    ));
    assert_eq!(layout.monitor, "current");
}

#[test]
fn tiny_recovered_window_geometry_cannot_panic_during_hit_testing() {
    let view = BoxView { scale: 1.5 };
    let mut app = BoxSession::default();
    for width in 1..=30 {
        for height in 1..=30 {
            app.layout.rect.width = width;
            app.layout.rect.height = height;
            for x in 0..width {
                for y in 0..height {
                    let _ = view.hit(&app, x, y);
                }
            }
        }
    }
}

#[test]
fn marquee_selects_intersections_and_restores_baseline_when_shrunk() {
    use desktop_organizer::ui::box_view::Marquee;
    let mut app = BoxSession::default();
    let view = BoxView { scale: 1.0 };
    let drag = Marquee {
        origin: (8, 45),
        baseline: vec![4],
    };
    drag.update(&view, &mut app, 200, 180);
    assert_eq!(app.selected, vec![4, 0, 1, 2]);
    drag.update(&view, &mut app, 8, 45);
    assert_eq!(app.selected, vec![4]);
    app.scroll = 8;
    drag.update(&view, &mut app, 200, 100);
    assert_eq!(app.selected, vec![4, 8]);
}
