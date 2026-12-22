use super::*;
use crate::model::{IconSize, LayoutItem, NativeLayout, Rect, Screen};

fn measured(count: usize) -> AppResult<Desktop> {
    let items = (0..count)
        .map(|i| LayoutItem {
            key: None,
            unresolved_leaf: None,
            name: i.to_string(),
            kind: String::new(),
            size: None,
            modified: None,
        })
        .collect();
    let points = (0..count as i32)
        .map(|i| {
            Some(Point {
                x: 20 + i / 9 * 115,
                y: 7 + i % 9 * 150,
            })
        })
        .collect();
    let mut desktop = Desktop::listed_native(
        items,
        NativeLayout {
            points,
            icon: 74,
            step: Point { x: 115, y: 150 },
            grid: true,
            auto: false,
        },
    )?;
    desktop.reflow(vec![Screen {
        id: "fixture".into(),
        work: Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1394,
        },
        dpi: 144,
        physical_dpi: 144,
        line_px: 24,
        checkboxes: true,
        labels: (0..count).map(|i| vec![i.to_string()]).collect(),
    }])?;
    Ok(desktop)
}

#[test]
fn saved_large_survives_a_full_desktop_and_menu_change_then_fits_on_restart() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("settings-capacity")?;
    let launch = || Session::fixture(root.clone());
    let large = Some(IconSize::Large);
    launch().commit(Appearance {
        size: large,
        ..Default::default()
    })?;
    let settings = launch();
    let mut desktop = measured(177)?;
    let original = desktop.frames();
    assert_eq!(desktop.grid_centers().count(), 198);
    assert!(!desktop.can_apply(LayoutAction::Size(IconSize::Large)));
    start_size(&mut desktop, &settings, &settings.current());
    assert_eq!(settings.current().size, None);
    assert_eq!(desktop.frames(), original);
    assert!(!desktop.can_apply(LayoutAction::Undo));
    let night = menu::Mode::Custom;
    settings.commit(Appearance {
        mode: night,
        ..settings.current()
    })?;
    assert_eq!(settings.current().size, None);
    let restarted = launch();
    assert_eq!(restarted.current().mode, night);
    assert_eq!(restarted.current().size, large);
    let mut desktop = measured(176)?;
    start_size(&mut desktop, &restarted, &restarted.current());
    assert_eq!(desktop.icon_size(), large);
    assert_eq!(desktop.grid_centers().count(), 176);
    assert!(!desktop.can_apply(LayoutAction::Undo));
    for f in desktop.frames() {
        assert_eq!(f.image_size, 96);
        assert!(f.icon.right <= 2560 && f.icon.bottom <= 1394);
        assert_eq!(
            desktop.hit(Point {
                x: f.icon.left + 48,
                y: f.icon.top + 48
            }),
            Some(f.id)
        );
    }
    println!(
        "{} 177/198 fallback=74; night saved with size=large; restart 176/176 at 96px",
        crate::fixture::evidence(&root)
    );
    Ok(())
}
