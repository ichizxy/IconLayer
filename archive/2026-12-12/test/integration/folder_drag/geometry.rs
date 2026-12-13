use desktop_organizer::{
    application::box_session::BoxSession,
    domain::{
        dock::{DockAnchor, DockOptions, DockPresentation},
        folders::FolderLink,
        presentation::ViewMode,
    },
    ui::box_view::{BoxView, Hit},
};
fn session() -> BoxSession {
    let mut app = BoxSession::preview("geometry".into());
    app.layout.rect.width = 700;
    app.layout.rect.height = 500;
    app.folders = (1..=8)
        .map(|id| FolderLink {
            id,
            hidden: false,
            name: format!("folder {id}"),
            entries: 0,
        })
        .collect();
    app
}
fn check(view: &BoxView, app: &BoxSession) {
    let first = view.first_index(app);
    let id = app.folder_at(first).unwrap().id;
    let rect = view.item_rect(app, 0);
    let vertical = app
        .presentation
        .dock
        .as_ref()
        .map_or(view.columns(app) == 1, |d| d.options.vertical());
    let mut found = [false; 2];
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            if view.hit(app, x, y) != Hit::Folder(id) {
                continue;
            }
            let before = if vertical {
                y - rect.y < rect.height / 4
            } else {
                x - rect.x < rect.width / 4
            };
            let slot = usize::from(before);
            if found[slot] {
                continue;
            }
            let spot = view.folder_drop_spot(app, x, y).unwrap();
            assert_eq!(spot.id, id);
            assert_eq!(spot.before, before);
            assert_eq!(spot.marker, spot.marker.intersection(view.viewport(app)));
            found[slot] = true;
        }
    }
    assert_eq!(found, [true, true]);
    assert!(view.folder_drop_spot(app, -1, -1).is_none());
}
#[test]
fn grid_and_details_share_full_item_insertion_and_inside_drop_geometry() {
    for scale in [1., 1.5, 2.] {
        for mode in ViewMode::ALL {
            let mut app = session();
            app.presentation.view = mode;
            check(&BoxView { scale }, &app);
        }
    }
}
#[test]
fn dock_drop_regions_follow_direction_zoom_and_fractional_scroll() {
    for anchor in DockAnchor::ALL {
        for strength in [0., 0.4, 1.] {
            let mut app = session();
            app.presentation.dock = Some(DockPresentation {
                options: DockOptions {
                    anchor,
                    zoom: true,
                    max_length: 700,
                    ..Default::default()
                },
                box_layout: Default::default(),
            });
            app.dock_hover.focus = 2.;
            app.dock_hover.strength = strength;
            app.set_scroll_position(1.25);
            check(&BoxView { scale: 1.5 }, &app);
        }
    }
}
