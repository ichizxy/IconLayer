use super::*;
use crate::domain::{
    catalog::{Availability, Item, ItemKind, ItemTarget},
    desktop_surface::{DesktopPosition, DesktopSurface},
};

#[test]
fn titleless_desktop_uses_grid_without_box_background_or_preview_chrome() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let mut app = BoxSession::preview("Desktop".into());
        app.desktop_surface = true;
        app.layout.opacity = 100;
        app.layout.pass_blank = false;
        app.layout.rect.width = (640. * scale) as i32;
        app.layout.rect.height = (480. * scale) as i32;
        app.items = (0..2)
            .map(|i| Item {
                target: ItemTarget::Shell(format!("test-{i}")),
                name: format!("中文图标 {i}"),
                kind: ItemKind::Shell,
                availability: Availability::Available,
                metadata: Default::default(),
            })
            .collect();
        app.presentation.desktop = Some(DesktopSurface {
            positions: app
                .items
                .iter()
                .enumerate()
                .map(|(i, item)| DesktopPosition {
                    target: item.target.clone(),
                    x: 96 + 96 * i as i32,
                    y: 100,
                })
                .collect(),
        });
        let view = BoxView { scale };
        assert!(!view.has_title(&app));
        assert!(!view.has_status(&app));
        assert_eq!(
            view.viewport(&app),
            Rect {
                x: 0,
                y: 0,
                width: app.layout.rect.width,
                height: app.layout.rect.height
            }
        );
        assert_eq!(view.hit(&app, 1, 1), crate::ui::box_view::Hit::Blank);
        assert!(view.interactive(&app, 1, 1));
        let bounds = view.item_bounds(&app, 0);
        assert_eq!((bounds.x, bounds.y), (view.px(96), view.px(100)));
        assert_eq!(
            view.hit(&app, bounds.x + 2, bounds.y + 2),
            crate::ui::box_view::Hit::Item(0)
        );
        app.focused = Some(app.items[0].target.clone());
        assert_eq!(
            view.navigate(&app, crate::ui::navigation::Direction::Right),
            Some(1)
        );
        for region_input in [false, true] {
            let (mut back, mut front) = compose(&app, &view, region_input).unwrap();
            assert_eq!(back.pixels()[0], 0);
            assert_eq!(front.pixels()[0], if region_input { 0 } else { 0x01000000 });
        }
        app.layout.pass_blank = true;
        assert!(!view.interactive(&app, 1, 1));
        let (mut back, mut front) = compose(&app, &view, false).unwrap();
        assert_eq!(back.pixels()[0], 0);
        assert_eq!(front.pixels()[0], 0);
        assert!(view.interactive(&app, bounds.x + 2, bounds.y + 2));
    }
}
