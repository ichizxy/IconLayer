use desktop_organizer::domain::{layout::Rect, layout_snap::*};

fn area() -> Rect {
    Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    }
}
fn apply(
    options: SnapOptions,
    rect: Rect,
    mode: SnapMode,
    work: Rect,
    dpi: u32,
    neighbors: &[Rect],
) -> Rect {
    options.apply(
        rect,
        mode,
        SnapEnvironment {
            work,
            dpi,
            neighbors,
            minimum: (260, 160),
            maximum: (2400, 2000),
        },
    )
}
#[test]
fn existing_settings_default_to_free_motion_and_invalid_grid_values_are_rejected() {
    use desktop_organizer::domain::presentation::BoxPresentation;
    let display: BoxPresentation = serde_json::from_str("{}").unwrap();
    assert_eq!(display.snapping, SnapOptions::default());
    let rect = Rect {
        x: 7,
        y: 9,
        width: 319,
        height: 201,
    };
    assert_eq!(
        apply(display.snapping, rect, SnapMode::Move, area(), 144, &[]),
        rect
    );
    assert!(
        serde_json::from_str::<BoxPresentation>(r#"{"snapping":{"grid":"Arbitrary"}}"#).is_err()
    );
}
#[test]
fn grid_tracks_each_monitors_work_origin_and_dpi_including_negative_coordinates() {
    let options = SnapOptions {
        edges: false,
        grid: GridStep::Sixteen,
    };
    for (dpi, step) in [(96, 16), (144, 24), (192, 32)] {
        let work = Rect {
            x: -2560,
            y: -300,
            width: 2560,
            height: 1400,
        };
        let rect = Rect {
            x: work.x + step + step / 3,
            y: work.y + step + step / 3,
            width: 420,
            height: 440,
        };
        let snapped = apply(options, rect, SnapMode::Move, work, dpi, &[]);
        assert_eq!((snapped.x, snapped.y), (work.x + step, work.y + step));
        assert_eq!((snapped.width, snapped.height), (420, 440));
    }
}
#[test]
fn screen_edges_override_grid_and_only_attract_within_the_dpi_scaled_distance() {
    let options = SnapOptions {
        edges: true,
        grid: GridStep::Sixteen,
    };
    let rect = Rect {
        x: 7,
        y: 9,
        width: 300,
        height: 200,
    };
    assert_eq!(
        apply(options, rect, SnapMode::Move, area(), 96, &[]),
        Rect { x: 0, y: 0, ..rect }
    );
    let rect = Rect {
        x: 1613,
        y: 835,
        ..rect
    };
    let result = apply(options, rect, SnapMode::Move, area(), 96, &[]);
    assert_eq!(
        (result.x + result.width, result.y + result.height),
        (1920, 1040)
    );
    let options = SnapOptions {
        edges: true,
        grid: GridStep::Off,
    };
    let rect = Rect {
        x: 17,
        y: 100,
        width: 300,
        height: 200,
    };
    assert_eq!(apply(options, rect, SnapMode::Move, area(), 96, &[]).x, 17);
    assert_eq!(apply(options, rect, SnapMode::Move, area(), 144, &[]).x, 0);
}
#[test]
fn neighboring_boxes_attract_only_when_the_other_axis_overlaps() {
    let options = SnapOptions {
        edges: true,
        grid: GridStep::Off,
    };
    let rect = Rect {
        x: 411,
        y: 110,
        width: 200,
        height: 100,
    };
    let neighbor = Rect {
        x: 100,
        y: 100,
        width: 300,
        height: 250,
    };
    assert_eq!(
        apply(options, rect, SnapMode::Move, area(), 96, &[neighbor]).x,
        400
    );
    let distant = Rect {
        y: 1000,
        ..neighbor
    };
    assert_eq!(
        apply(options, rect, SnapMode::Move, area(), 96, &[distant]).x,
        411
    );
}
#[test]
fn resize_preserves_opposite_edges_and_respects_minimum_and_maximum_sizes() {
    let options = SnapOptions {
        edges: false,
        grid: GridStep::Sixteen,
    };
    let rect = Rect {
        x: 101,
        y: 99,
        width: 319,
        height: 201,
    };
    let resized = apply(
        options,
        rect,
        SnapMode::Resize {
            left: true,
            right: false,
            top: true,
            bottom: false,
        },
        area(),
        96,
        &[],
    );
    assert_eq!((resized.x, resized.y), (96, 96));
    assert_eq!(
        (resized.x + resized.width, resized.y + resized.height),
        (420, 300)
    );
    let rect = Rect {
        x: 110,
        y: 100,
        width: 260,
        height: 160,
    };
    assert_eq!(
        apply(
            options,
            rect,
            SnapMode::Resize {
                left: true,
                right: false,
                top: false,
                bottom: false
            },
            area(),
            96,
            &[]
        ),
        rect
    );
    let rect = Rect {
        x: 115,
        y: 100,
        width: 2398,
        height: 160,
    };
    let result = apply(
        SnapOptions {
            edges: false,
            grid: GridStep::ThirtyTwo,
        },
        rect,
        SnapMode::Resize {
            left: false,
            right: true,
            top: false,
            bottom: false,
        },
        area(),
        96,
        &[],
    );
    assert_eq!((result.x, result.width), (115, 2400));
}
#[test]
fn snapping_settings_roundtrip_and_organization_restore_preserve_layout_and_file_identity() {
    use desktop_organizer::{
        application::workspace::{DisplayEdit, Workspace},
        domain::organizer::Config,
    };
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop");
    let mut model = Workspace::new(Config::default(), vec![root]).unwrap();
    let original = model.config().clone();
    let options = SnapOptions {
        edges: true,
        grid: GridStep::ThirtyTwo,
    };
    model
        .edit_display(1, DisplayEdit::Snapping(options))
        .unwrap();
    let reloaded: Config =
        serde_json::from_slice(&serde_json::to_vec(model.config()).unwrap()).unwrap();
    reloaded.validate().unwrap();
    assert_eq!(reloaded.presentation[&1].snapping, options);
    assert_eq!(
        reloaded.groups[0].layout.rect,
        original.groups[0].layout.rect
    );
    assert_eq!(reloaded.references, original.references);
    model.restore_organization(original).unwrap();
    assert!(
        model
            .config()
            .presentation
            .get(&1)
            .is_none_or(|p| p.snapping == SnapOptions::default())
    );
}
#[test]
fn extreme_coordinates_and_invalid_dpi_do_not_overflow_or_change_move_size() {
    let options = SnapOptions {
        edges: true,
        grid: GridStep::ThirtyTwo,
    };
    let rect = Rect {
        x: i32::MAX - 20,
        y: i32::MIN + 20,
        width: 10,
        height: 20,
    };
    for dpi in [0, u32::MAX] {
        let result = apply(
            options,
            rect,
            SnapMode::Move,
            Rect {
                x: i32::MIN,
                y: i32::MIN,
                width: i32::MAX,
                height: i32::MAX,
            },
            dpi,
            &[Rect {
                x: i32::MAX - 2,
                y: i32::MIN,
                width: 100,
                height: 300,
            }],
        );
        assert_eq!((result.width, result.height), (10, 20));
    }
}

#[test]
fn collapsed_recovery_uses_the_visible_title_and_expansion_recovers_the_full_box() {
    use desktop_organizer::domain::layout::{BoxLayout, Monitor};
    let monitor = Monitor {
        name: "negative".into(),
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
        dpi: 144,
        primary: true,
    };
    let mut layout = BoxLayout {
        rect: Rect {
            x: -2000,
            y: 1340,
            width: 420,
            height: 440,
        },
        monitor: monitor.name.clone(),
        collapsed: true,
        ..Default::default()
    };
    layout.recover(std::slice::from_ref(&monitor));
    assert_eq!((layout.rect.y, layout.rect.height), (1340, 440));
    layout.collapsed = false;
    layout.recover(std::slice::from_ref(&monitor));
    assert_eq!((layout.rect.y, layout.rect.height), (960, 440));
}
