use desktop_organizer::{
    application::{
        desktop_toggle::{DesktopToggle, Phase},
        workspace::Workspace,
    },
    domain::{desktop_gesture::*, organizer::Config},
};
#[test]
fn hidden_context_captures_only_an_approved_pair_and_keeps_motion_unconsumed() {
    let mut d = ContextClick::default();
    let mut unknown = sample(0, 0, 10, 1);
    unknown.surface = None;
    assert!(!d.accept(Event::Down, unknown, limits()).consume);
    assert!(!d.accept(Event::Up, unknown, limits()).consume);
    assert!(
        d.accept(Event::Down, sample(-100, 10, 100, 1), limits())
            .consume
    );
    assert!(
        !d.accept(Event::Move, sample(-99, 10, 150, 1), limits())
            .consume
    );
    let result = d.accept(Event::Up, sample(-99, 10, 200, 1), limits());
    assert!(result.consume);
    assert_eq!(result.pair.unwrap().points[0], Point { x: -100, y: 10 });
    assert!(!d.tracking());
    assert!(
        !d.accept(Event::Up, sample(-99, 10, 220, 1), limits())
            .consume
    );
}
#[test]
fn context_drag_cancel_mode_change_and_unknown_release_are_balanced_without_a_menu() {
    for mode in 0..4 {
        let mut d = ContextClick::default();
        d.accept(Event::Down, sample(10, 10, 100, 1), limits());
        let mut release = sample(10, 10, 200, 1);
        match mode {
            0 => {
                d.accept(Event::Move, sample(100, 100, 120, 1), limits());
            }
            1 => d.cancel(),
            2 => release.surface.as_mut().unwrap().revision = 2,
            _ => release.surface = None,
        }
        let result = d.accept(Event::Up, release, limits());
        assert!(result.consume);
        assert!(result.pair.is_none());
        assert!(!d.tracking());
    }
}
#[test]
fn context_other_buttons_cancel_and_long_hold_uses_release_time_without_idle_timers() {
    let mut d = ContextClick::default();
    d.accept(Event::Down, sample(0, 0, 100, 1), limits());
    assert!(
        !d.accept(Event::Cancel, sample(0, 0, 110, 1), limits())
            .consume
    );
    assert!(
        d.accept(Event::Up, sample(0, 0, 120, 1), limits())
            .pair
            .is_none()
    );
    d.accept(Event::Down, sample(0, 0, u32::MAX - 100, 1), limits());
    let result = d.accept(Event::Up, sample(0, 0, 5000, 1), limits());
    assert!(result.consume);
    assert_eq!(result.pair.unwrap().completed_at, 5000);
    d.reset();
    assert!(!d.tracking());
}
fn limits() -> Limits {
    Limits {
        millis: 500,
        double_width: 8,
        double_height: 8,
        drag_width: 8,
        drag_height: 8,
    }
}
fn sample(x: i32, y: i32, time: u32, revision: u64) -> Sample {
    Sample {
        point: Point { x, y },
        time,
        surface: Some(Surface { id: 7, revision }),
    }
}
fn click(detector: &mut DoubleClick, x: i32, y: i32, time: u32, revision: u64) -> Option<Pair> {
    detector.accept(Event::Down, sample(x, y, time, revision), limits());
    detector.accept(
        Event::Up,
        sample(x, y, time.wrapping_add(20), revision),
        limits(),
    )
}
#[test]
fn double_click_uses_full_clicks_surface_revision_time_and_negative_screen_coordinates() {
    let mut d = DoubleClick::default();
    assert!(click(&mut d, -2000, -50, 100, 1).is_none());
    let pair = click(&mut d, -1998, -49, 220, 1).unwrap();
    assert_eq!(pair.surface, Surface { id: 7, revision: 1 });
    assert_eq!(pair.points[0], Point { x: -2000, y: -50 });
    assert_eq!(pair.completed_at, 240);
    assert!(click(&mut d, -1998, -49, 300, 1).is_none());
    assert!(!d.tracking());
}
#[test]
fn dragging_out_and_back_cancel_other_buttons_and_unknown_or_modified_surfaces_do_not_toggle() {
    let mut d = DoubleClick::default();
    click(&mut d, 10, 10, 10, 1);
    d.accept(Event::Down, sample(10, 10, 100, 1), limits());
    assert!(d.tracking());
    d.accept(Event::Move, sample(100, 100, 110, 1), limits());
    d.accept(Event::Move, sample(10, 10, 115, 1), limits());
    assert!(
        d.accept(Event::Up, sample(10, 10, 120, 1), limits())
            .is_none()
    );
    assert!(click(&mut d, 10, 10, 200, 1).is_none());
    let mut rejected = sample(10, 10, 240, 1);
    rejected.surface = None;
    d.accept(Event::Down, rejected, limits());
    assert!(click(&mut d, 10, 10, 300, 1).is_none());
    d.accept(Event::Cancel, sample(10, 10, 340, 1), limits());
    assert!(click(&mut d, 10, 10, 400, 1).is_none());
}
#[test]
fn moved_icons_surface_change_stale_or_far_apart_clicks_and_long_presses_are_rejected() {
    for mode in 0..5 {
        let mut d = DoubleClick::default();
        click(&mut d, 0, 0, 100, 1);
        let mut next = sample(0, 0, 200, 1);
        match mode {
            0 => next.surface.as_mut().unwrap().revision = 2,
            1 => next.surface.as_mut().unwrap().id = 8,
            2 => next.time = 800,
            3 => next.point.x = 20,
            _ => {}
        }
        d.accept(Event::Down, next, limits());
        next.time = next.time.wrapping_add(if mode == 4 { 600 } else { 20 });
        assert!(d.accept(Event::Up, next, limits()).is_none());
    }
    let mut d = DoubleClick::default();
    d.accept(Event::Down, sample(0, 0, 10, 1), limits());
    assert!(d.accept(Event::Up, sample(0, 0, 20, 2), limits()).is_none());
}
#[test]
fn tick_wrap_and_extreme_coordinates_are_safe_and_a_new_pair_can_follow_rejection() {
    let mut d = DoubleClick::default();
    click(&mut d, i32::MIN + 2, i32::MAX - 2, u32::MAX - 100, 1);
    assert!(click(&mut d, i32::MIN + 3, i32::MAX - 3, 30, 1).is_some());
    click(&mut d, i32::MIN, i32::MIN, 100, 1);
    assert!(click(&mut d, i32::MAX, i32::MAX, 200, 1).is_none());
    assert!(click(&mut d, i32::MAX, i32::MAX, 300, 1).is_some());
}
#[test]
fn visibility_preserves_both_original_states_and_failed_restore_remains_retryable() {
    for original in [true, false] {
        let mut s = DesktopToggle::default();
        let token = s.begin_hide().unwrap();
        assert!(!s.hidden());
        assert!(s.begin_hide().is_none());
        assert!(s.hide_finished(token, Ok(original)));
        assert!(s.hidden());
        assert_eq!(s.original(), Some(original));
        let (show, captured) = s.begin_show().unwrap();
        assert_eq!(captured, original);
        assert!(s.hidden());
        assert!(s.show_finished(show, false));
        assert_eq!(s.phase(), Phase::Hidden(original));
        let (retry, _) = s.begin_show().unwrap();
        assert!(s.show_finished(retry, true));
        assert_eq!(s.phase(), Phase::Visible);
        assert_eq!(s.original(), None);
    }
}
#[test]
fn cancellation_and_late_completions_never_overwrite_a_new_visibility_interval() {
    let mut s = DesktopToggle::default();
    let old = s.begin_hide().unwrap();
    s.cancel_hide();
    let fresh = s.begin_hide().unwrap();
    assert!(!s.hide_finished(old, Ok(true)));
    assert!(s.hide_finished(fresh, Ok(false)));
    let (show, _) = s.begin_show().unwrap();
    assert!(!s.show_finished(show.wrapping_sub(1), true));
    assert!(s.hidden());
    assert!(s.show_finished(show, true));
    let failed = s.begin_hide().unwrap();
    assert!(s.hide_finished(failed, Err(())));
    assert_eq!(s.phase(), Phase::Visible);
}
#[test]
fn legacy_preferences_default_on_and_runtime_switch_survives_organization_undo_but_restores_from_backup()
 {
    let mut json = serde_json::to_value(Config::default()).unwrap();
    json["preferences"]
        .as_object_mut()
        .unwrap()
        .remove("double_click_desktop");
    let old: Config = serde_json::from_value(json).unwrap();
    assert!(old.preferences.double_click_desktop);
    let mut model = Workspace::new(old.clone(), Vec::new()).unwrap();
    model.set_double_click_desktop(false);
    model.restore_organization(old.clone()).unwrap();
    assert!(!model.config().preferences.double_click_desktop);
    model.restore_backup(old, &[]).unwrap();
    assert!(model.config().preferences.double_click_desktop);
    assert!(
        serde_json::from_slice::<Config>(&serde_json::to_vec(model.config()).unwrap())
            .unwrap()
            .preferences
            .double_click_desktop
    );
}
