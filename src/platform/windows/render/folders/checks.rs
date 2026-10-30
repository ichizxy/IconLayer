use super::*;
#[test]
fn hidden_preview_is_gray_without_changing_the_complete_item_geometry() {
    use crate::domain::folders::FolderLink;
    let mut app = BoxSession::preview("hidden".into());
    app.layout.rect.width = 700;
    app.layout.rect.height = 400;
    app.folders = vec![FolderLink {
        id: 1,
        name: "preview".into(),
        entries: 0,
        hidden: false,
    }];
    let view = BoxView { scale: 1.5 };
    let bounds = view.item_rect(&app, 0);
    let icon = view.icon_rect(&app, 0);
    let index =
        ((icon.y + icon.height / 2) * app.layout.rect.width + icon.x + icon.width / 2) as usize;
    let (_, mut visible) = super::super::compose(&app, &view, true).unwrap();
    let normal = visible.pixels()[index];
    app.folders[0].hidden = true;
    let (_, mut hidden) = super::super::compose(&app, &view, true).unwrap();
    let gray = hidden.pixels()[index];
    assert_ne!(normal, gray);
    assert_eq!(gray & 255, (gray >> 8) & 255);
    assert_eq!(gray & 255, (gray >> 16) & 255);
    assert!(gray >> 24 > 0 && gray >> 24 < normal >> 24);
    assert_eq!(view.item_rect(&app, 0), bounds);
    assert_eq!(
        view.hit(&app, icon.x + icon.width / 2, icon.y + icon.height / 2),
        crate::ui::box_view::Hit::Folder(1)
    );
}
#[test]
fn insertion_marker_is_local_and_clearing_it_restores_the_original_composition() {
    use crate::domain::{
        dock::{DockOptions, DockPresentation},
        folders::FolderLink,
    };
    let mut app = BoxSession::preview("marker".into());
    app.layout.rect.width = 700;
    app.layout.rect.height = 400;
    app.folders = vec![FolderLink {
        id: 7,
        hidden: false,
        name: "node".into(),
        entries: 0,
    }];
    app.presentation.dock = Some(DockPresentation {
        options: DockOptions {
            zoom: true,
            ..Default::default()
        },
        box_layout: Default::default(),
    });
    let view = BoxView { scale: 1.5 };
    let rect = view.item_rect(&app, 0);
    let marker = (rect.y..rect.y + rect.height)
        .find_map(|y| {
            (rect.x..rect.x + rect.width).find_map(|x| {
                view.folder_drop_spot(&app, x, y)
                    .filter(|s| s.before)
                    .map(|s| s.marker)
            })
        })
        .unwrap();
    let (_, mut original) = super::super::compose(&app, &view, true).unwrap();
    let pixels = original.pixels().to_vec();
    app.folder_drop_marker = Some(marker);
    let (_, mut marked) = super::super::compose(&app, &view, true).unwrap();
    let mut changed = 0;
    for y in 0..view.height(&app) {
        for x in 0..app.layout.rect.width {
            let index = (y * app.layout.rect.width + x) as usize;
            if pixels[index] != marked.pixels()[index] {
                changed += 1;
                assert!(marker.contains(x, y));
                assert!(view.viewport(&app).contains(x, y));
                assert!(
                    view.visible_span(&app, y)
                        .is_some_and(|(a, b)| x >= a && x < b)
                );
            }
        }
    }
    assert!(changed > 0);
    app.folder_drop_marker = None;
    let (_, mut restored) = super::super::compose(&app, &view, true).unwrap();
    assert_eq!(pixels, restored.pixels());
}
#[test]
fn folder_only_dock_paints_a_real_symbol_and_keeps_reserved_regions_empty() {
    use crate::domain::{
        dock::{DockOptions, DockPresentation},
        folders::FolderLink,
    };
    for scale in [1., 1.5, 2.] {
        for strength in [0., 1.] {
            let mut app = BoxSession::preview("folder composition".into());
            app.folders = vec![FolderLink {
                id: 10,
                hidden: false,
                name: "虚拟文件夹".into(),
                entries: 3,
            }];
            app.layout.rect.width = 700;
            app.layout.rect.height = 400;
            app.presentation.dock = Some(DockPresentation {
                options: DockOptions {
                    zoom: true,
                    show_names: true,
                    name_size: 24,
                    ..Default::default()
                },
                box_layout: Default::default(),
            });
            app.dock_hover.focus = 0.;
            app.dock_hover.strength = strength;
            let view = BoxView { scale };
            let (mut back, mut front) = super::super::compose(&app, &view, true).unwrap();
            let icon = view.icon_rect(&app, 0);
            let x = icon.x + icon.width / 2;
            let y = icon.y + icon.height / 2;
            assert!(
                front.pixels()[(y * app.layout.rect.width + x) as usize] >> 24 > 0,
                "virtual folder symbol was not drawn"
            );
            for y in 0..view.height(&app) {
                for x in 0..app.layout.rect.width {
                    if view
                        .visible_span(&app, y)
                        .is_some_and(|(a, b)| x >= a && x < b)
                    {
                        continue;
                    }
                    let index = (y * app.layout.rect.width + x) as usize;
                    assert_eq!(front.pixels()[index], 0);
                    assert_eq!(back.pixels()[index], 0);
                }
            }
        }
    }
}
