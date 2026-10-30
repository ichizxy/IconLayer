use desktop_organizer::{
    application::{
        box_session::{BoxSession, DockHover},
        workspace::Workspace,
    },
    domain::{
        dock::*,
        layout::{BoxLayout, Monitor, Rect},
        organizer::Config,
    },
    ui::{
        box_view::{BoxView, Hit},
        dock_motion::DockMotion,
    },
};
use std::time::Duration;
fn app(anchor: DockAnchor, scale: f32, n: usize) -> BoxSession {
    let mut app = BoxSession::default();
    app.items.truncate(n);
    let options = DockOptions {
        anchor,
        direction: DockDirection::Vertical,
        zoom: true,
        zoom_percent: 250,
        influence_radius: 180,
        transition_ms: 140,
        name_size: 24,
        show_names: true,
        max_length: 960,
        ..Default::default()
    };
    let monitor = Monitor {
        name: "fixture".into(),
        bounds: Rect {
            x: -2560,
            y: 0,
            width: 2560,
            height: 1440,
        },
        work: Rect {
            x: -2560,
            y: 0,
            width: 2560,
            height: 1400,
        },
        dpi: (96.0 * scale) as u32,
        primary: true,
    };
    app.layout.rect =
        options.geometry(app.items.len(), &app.layout, std::slice::from_ref(&monitor));
    app.presentation.dock = Some(DockPresentation {
        options,
        box_layout: BoxLayout::default(),
    });
    app
}
#[test]
fn legacy_dock_options_keep_zoom_disabled_and_advanced_ranges_are_validated() {
    let old: DockOptions = serde_json::from_str(r#"{"icon_size":48,"single_click":true}"#).unwrap();
    assert!(!old.zoom);
    assert_eq!(old.name_size, 14);
    assert_eq!(old.peak_icon(), 48);
    for bad in [
        DockOptions {
            zoom_percent: 99,
            ..old.clone()
        },
        DockOptions {
            zoom_percent: 401,
            ..old.clone()
        },
        DockOptions {
            influence_radius: 19,
            ..old.clone()
        },
        DockOptions {
            influence_radius: 601,
            ..old.clone()
        },
        DockOptions {
            transition_ms: 2001,
            ..old.clone()
        },
        DockOptions {
            name_size: 7,
            ..old.clone()
        },
        DockOptions {
            name_size: 33,
            ..old.clone()
        },
    ] {
        assert!(bad.validate().is_err());
    }
    let options = DockOptions {
        zoom: true,
        zoom_percent: 400,
        influence_radius: 600,
        transition_ms: 2000,
        name_size: 32,
        ..old
    };
    options.validate().unwrap();
    assert_eq!(options.peak_icon(), 192);
}
#[test]
fn zoom_packs_neighbors_without_overlap_and_all_visible_item_pixels_share_hit_and_input_bounds() {
    for anchor in DockAnchor::ALL {
        for scale in [1.0, 1.5, 2.0] {
            for strength in [0.0, 0.5, 1.0] {
                let mut app = app(anchor, scale, 7);
                app.dock_hover = DockHover {
                    focus: 2.25,
                    strength,
                };
                app.layout.pass_blank = true;
                let view = BoxView { scale };
                let vertical = app.presentation.dock.as_ref().unwrap().options.vertical();
                let mut previous: Option<Rect> = None;
                for slot in 0..view.rows(&app).min(app.items.len()) {
                    let full = view.item_bounds(&app, slot);
                    let icon = view.icon_rect(&app, slot);
                    assert!(icon.width >= view.icon_size(&app));
                    assert!(icon.width <= view.px(120));
                    if let Some(before) = previous {
                        if vertical {
                            assert!(before.y + before.height <= full.y);
                        } else {
                            assert!(before.x + before.width <= full.x);
                        }
                    }
                    previous = Some(full);
                    let rect = view.item_rect(&app, slot);
                    for (x, y) in [
                        (rect.x + 1, rect.y + 1),
                        (rect.x + rect.width / 2, rect.y + rect.height / 2),
                        (rect.x + rect.width - 1, rect.y + rect.height - 1),
                    ] {
                        if rect.width > 2 && rect.height > 2 && view.inside(&app, x, y) {
                            assert_eq!(
                                view.hit(&app, x, y),
                                Hit::Item(slot),
                                "{anchor:?} {scale} {strength} {slot}"
                            );
                            assert!(
                                view.interactive_spans(&app, y)
                                    .iter()
                                    .any(|(a, b)| x >= *a && x < *b)
                            );
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn reserved_but_undrawn_cross_space_is_outside_even_when_blank_passthrough_is_disabled() {
    for anchor in DockAnchor::ALL {
        let mut app = app(anchor, 1.0, 4);
        let view = BoxView { scale: 1.0 };
        app.layout.pass_blank = false;
        let tray = view.dock_visible_rect(&app);
        for y in 0..view.height(&app) {
            for x in [0, app.layout.rect.width / 2, app.layout.rect.width - 1] {
                if !tray.contains(x, y) {
                    assert_eq!(view.hit(&app, x, y), Hit::Outside);
                    assert!(!view.interactive(&app, x, y));
                }
            }
        }
        let rest = tray;
        app.dock_hover = DockHover {
            focus: 1.0,
            strength: 1.0,
        };
        let peak = view.dock_visible_rect(&app);
        if app.presentation.dock.as_ref().unwrap().options.vertical() {
            assert!(peak.width > rest.width);
        } else {
            assert!(peak.height > rest.height);
        }
        let rects = view.dock_interactive_rects(&app);
        for y in 0..view.height(&app) {
            assert_eq!(
                view.interactive_spans(&app, y),
                view.dock_spans(&app, y, &rects)
            );
        }
    }
}
#[test]
fn first_and_last_zoomed_icons_remain_reachable_and_scrolling_stays_in_base_row_units() {
    for n in [1, 5, 36] {
        for focus in [0, n - 1] {
            let mut app = app(DockAnchor::Bottom, 1.0, n);
            let view = BoxView { scale: 1.0 };
            let maximum = view.maximum_scroll(&app);
            if focus == n - 1 {
                app.set_scroll_position(maximum);
            }
            app.dock_hover = DockHover {
                focus: focus as f64,
                strength: 1.0,
            };
            assert_eq!(view.maximum_scroll(&app), maximum);
            let slot = focus - view.first_index(&app);
            let icon = view.icon_rect(&app, slot);
            let viewport = view.viewport(&app);
            assert!(
                icon.x >= viewport.x,
                "n={n} focus={focus} {icon:?} {viewport:?}"
            );
            assert!(icon.x + icon.width <= viewport.x + viewport.width);
            let point = (icon.x + icon.width / 2, icon.y + icon.height / 2);
            assert_eq!(view.hit(&app, point.0, point.1), Hit::Item(focus));
        }
    }
}
#[test]
fn finite_hover_motion_handles_retarget_leave_immediate_and_invalid_values_without_idle_work() {
    let mut motion = DockMotion::default();
    let mut value = DockHover::default();
    assert!(motion.advance(Duration::from_secs(1)).is_none());
    assert!(motion.target(value, Some(3.0), 140).is_none());
    assert!(motion.active());
    value = motion.advance(Duration::from_millis(70)).unwrap();
    assert!(value.strength > 0.0 && value.strength < 1.0);
    assert_eq!(value.focus, 3.0);
    motion.target(value, Some(4.0), 140);
    let retargeted = motion.advance(Duration::ZERO).unwrap();
    assert_eq!(retargeted, value);
    value = motion.advance(Duration::from_millis(140)).unwrap();
    assert_eq!(
        value,
        DockHover {
            focus: 4.0,
            strength: 1.0
        }
    );
    assert!(!motion.active());
    motion.target(value, None, 140);
    value = motion.advance(Duration::from_millis(140)).unwrap();
    assert_eq!(value.strength, 0.0);
    assert!(!motion.active());
    assert!(motion.advance(Duration::from_secs(1)).is_none());
    assert_eq!(
        motion.target(value, Some(2.0), 0).unwrap(),
        DockHover {
            focus: 2.0,
            strength: 1.0
        }
    );
    assert!(!motion.active());
    let bad = DockHover {
        focus: f64::NAN,
        strength: f64::INFINITY,
    };
    let clean = motion.target(bad, Some(1.0), 0).unwrap();
    assert!(clean.focus.is_finite() && clean.strength.is_finite());
}
#[test]
fn advanced_dock_options_roundtrip_and_organization_restore_keep_membership_and_original_box() {
    let mut model = Workspace::new(Config::default(), Vec::new()).unwrap();
    let before = model.config().clone();
    let options = DockOptions {
        zoom: true,
        zoom_percent: 325,
        influence_radius: 220,
        transition_ms: 450,
        name_size: 27,
        ..Default::default()
    };
    model.configure_dock(2, Some(options.clone()), &[]).unwrap();
    let restored: Config =
        serde_json::from_slice(&serde_json::to_vec(&model.backup_snapshot().unwrap()).unwrap())
            .unwrap();
    restored.validate().unwrap();
    assert_eq!(
        restored.presentation[&2].dock.as_ref().unwrap().options,
        options
    );
    assert_eq!(restored.manual, before.manual);
    assert_eq!(restored.references, before.references);
    model.restore_organization(before.clone()).unwrap();
    assert!(
        model
            .config()
            .presentation
            .get(&2)
            .is_none_or(|p| p.dock.is_none())
    );
    assert_eq!(model.config().groups[1].layout, before.groups[1].layout);
}
