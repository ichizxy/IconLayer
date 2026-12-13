use desktop_organizer::{
    application::{box_session::BoxSession, workspace::Workspace},
    domain::{
        appearance::*,
        organizer::{Config, Preferences},
        presentation::{BoxPresentation, ViewMode},
    },
    ui::box_view::{BoxView, Hit},
};
fn model() -> Workspace {
    Workspace::new(Config::default(), Vec::new()).unwrap()
}
fn encoded(model: &Workspace) -> Vec<u8> {
    serde_json::to_vec(model.config()).unwrap()
}
#[test]
fn rgb_hex_is_explicit_and_malformed_colors_are_rejected_before_loading() {
    assert_eq!(Rgb::parse(" #abc123 ").unwrap().hex(), "#ABC123");
    assert_eq!(Rgb::parse("000000").unwrap(), Rgb::new(0, 0, 0));
    for text in ["#123", "#FFFFFF00", "#GG0000", "#éFFFF", "-12345"] {
        assert!(Rgb::parse(text).is_err());
    }
    assert_eq!(
        serde_json::to_string(&Rgb::new(22, 33, 48)).unwrap(),
        "\"#162130\""
    );
    assert!(serde_json::from_str::<Rgb>("123456").is_err());
    assert!(serde_json::from_str::<Rgb>("\"#broken\"").is_err());
}
#[test]
fn legacy_preferences_keep_existing_dark_colors_geometry_and_per_box_opacity() {
    let preferences: Preferences = serde_json::from_str("{}").unwrap();
    assert_eq!(preferences.appearance, Appearance::default());
    let style = preferences.appearance;
    assert_eq!(style.body.color, Rgb::new(22, 33, 48));
    assert_eq!(style.body.alpha(130), 130);
    assert_eq!(style.title.alpha(0), 0);
    let display: BoxPresentation = serde_json::from_str("{}").unwrap();
    assert!(display.appearance.is_none());
    let app = BoxSession::default();
    let view = BoxView { scale: 1.0 };
    assert_eq!(view.viewport(&app).y, 48);
    assert!(view.has_title(&app) && view.has_status(&app));
}
#[test]
fn shared_and_individual_styles_inherit_without_changing_membership_or_geometry() {
    let mut model = model();
    let original = model.config().clone();
    let light = Appearance::light();
    let mut custom = light.clone();
    custom.body.color = Rgb::new(80, 30, 60);
    model
        .apply_appearances(light.clone(), [(2, Some(custom.clone()))].into())
        .unwrap();
    assert_eq!(model.config().effective_appearance(1), light);
    assert_eq!(model.config().effective_appearance(2), custom);
    model
        .apply_appearances(Appearance::default(), Default::default())
        .unwrap();
    assert_eq!(model.config().effective_appearance(2), custom);
    model
        .apply_appearances(Appearance::default(), [(2, None)].into())
        .unwrap();
    assert_eq!(
        model.config().effective_appearance(2),
        Appearance::default()
    );
    assert_eq!(model.config().groups[1].layout, original.groups[1].layout);
    assert_eq!(model.config().manual, original.manual);
    assert_eq!(model.config().references, original.references);
}
#[test]
fn invalid_color_model_unknown_and_native_group_edits_are_atomic() {
    let mut config = Config::default();
    config.presentation.insert(
        3,
        BoxPresentation {
            desktop: Some(Default::default()),
            ..Default::default()
        },
    );
    let mut model = Workspace::new(config, Vec::new()).unwrap();
    let original = encoded(&model);
    for (global, overrides) in [
        (
            Appearance {
                corner_radius: 49,
                ..Default::default()
            },
            Default::default(),
        ),
        (Appearance::light(), [(u64::MAX, None)].into()),
        (
            Appearance::light(),
            [(3, Some(Appearance::default()))].into(),
        ),
    ] {
        assert!(model.apply_appearances(global, overrides).is_err());
        assert_eq!(encoded(&model), original);
    }
}
#[test]
fn backup_and_organization_undo_restore_shared_style_while_preserving_hotkeys() {
    let mut model = model();
    let original = model.config().clone();
    model
        .apply_appearances(
            Appearance::light(),
            [(
                2,
                Some(Appearance {
                    title_visible: false,
                    ..Default::default()
                }),
            )]
            .into(),
        )
        .unwrap();
    let backup = model.backup_snapshot().unwrap();
    let restored: Config = serde_json::from_slice(&serde_json::to_vec(&backup).unwrap()).unwrap();
    restored.validate().unwrap();
    assert_eq!(
        restored.effective_appearance(2),
        model.config().effective_appearance(2)
    );
    model.set_hotkey_enabled(false);
    model.restore_organization(original).unwrap();
    assert_eq!(model.config().preferences.appearance, Appearance::default());
    assert!(!model.config().preferences.hotkey_enabled);
}
#[test]
fn titleless_layout_has_content_in_the_former_caption_and_no_invisible_status_strip() {
    for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
        for mode in ViewMode::ALL {
            for radius in [0, 12, 48] {
                let mut app = BoxSession::default();
                app.appearance.title_visible = false;
                app.appearance.corner_radius = radius;
                app.layout.rect.width = 600;
                app.layout.rect.height = 420;
                app.presentation.view = mode;
                app.layout.pass_blank = true;
                app.set_scroll_position(0.35);
                let view = BoxView { scale };
                assert!(!view.has_title(&app) && !view.has_status(&app));
                assert_eq!(view.viewport(&app).y, view.px(12));
                let first = view.item_rect(&app, 0);
                if first.width > 0 && first.height > 0 {
                    let p = (first.x + first.width / 2, first.y + first.height / 2);
                    assert_eq!(view.hit(&app, p.0, p.1), Hit::Item(0));
                    assert_eq!(view.pointer_hit(&app, p.0, p.1, true), Hit::Title);
                }
                for y in (0..view.height(&app)).step_by(7) {
                    let spans = view.interactive_spans(&app, y);
                    for x in (0..app.layout.rect.width).step_by(7) {
                        let hit = view.hit(&app, x, y);
                        assert!(!matches!(
                            hit,
                            Hit::Title | Hit::Status | Hit::Collapse | Hit::Close
                        ));
                        assert_eq!(
                            view.interactive(&app, x, y),
                            spans.iter().any(|(a, b)| x >= *a && x < *b),
                            "scale {scale},radius {radius},mode {mode:?},point {x},{y}"
                        );
                    }
                }
            }
        }
    }
}
#[test]
fn visual_strength_and_color_never_change_blank_passthrough_or_alt_resize_semantics() {
    let mut app = BoxSession::default();
    app.appearance.title_visible = false;
    app.items.clear();
    let view = BoxView { scale: 1.5 };
    for blank in [false, true] {
        app.layout.pass_blank = blank;
        let before = view.interactive_spans(&app, 100);
        app.appearance.body.opacity = 0;
        app.appearance.title.opacity = 0;
        app.appearance.body.color = Rgb::new(200, 10, 40);
        app.layout.opacity = 0;
        assert_eq!(view.interactive_spans(&app, 100), before);
        assert_eq!(
            view.pointer_hit(&app, 100, 100, true),
            if blank { Hit::Blank } else { Hit::Title }
        );
        assert_eq!(view.pointer_hit(&app, 2, 100, true), Hit::Resize);
    }
}
#[test]
fn entering_titleless_expands_collapsed_boxes_and_dock_restore_cannot_reintroduce_collapse() {
    let mut config = Config::default();
    config.groups[1].layout.collapsed = true;
    let mut model = Workspace::new(config, Vec::new()).unwrap();
    model
        .configure_dock(2, Some(Default::default()), &[])
        .unwrap();
    let style = Appearance {
        title_visible: false,
        ..Default::default()
    };
    model
        .apply_appearances(style.clone(), Default::default())
        .unwrap();
    model.configure_dock(2, None, &[]).unwrap();
    assert!(!model.config().groups[1].layout.collapsed);
    model.config().validate().unwrap();
    let mut config = model.config().clone();
    config.preferences.appearance = Appearance::default();
    config.groups[1].layout.collapsed = true;
    let mut model = Workspace::new(config, Vec::new()).unwrap();
    model
        .configure_dock(2, Some(Default::default()), &[])
        .unwrap();
    model.apply_appearances(style, Default::default()).unwrap();
    model.reset_display(2).unwrap();
    assert!(!model.config().groups[1].layout.collapsed);
    model.config().validate().unwrap();
}
