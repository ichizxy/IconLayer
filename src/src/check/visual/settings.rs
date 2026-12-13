use super::*;
use crate::model::{IconSize, LayoutItem, NativeLayout};

#[test]
fn settings_paint_real_link_overlay_checkboxes_and_sizes() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = fixture::fresh_dir("settings-render")?;
        let link = dir.join("示例.lnk");
        fixture::shortcut(
            &link,
            &std::env::current_exe().map_err(|e| e.to_string())?,
            &dir,
        )?;
        let item = Item {
            name: "示例".into(),
            source: link.into_os_string(),
        };
        let bounds = rect(420, 460);
        let layout = Layout {
            bounds,
            monitors: vec![Monitor {
                id: "test".into(),
                work: bounds,
                dpi: 144,
            }],
        };
        let mut desktop = Desktop::listed_native(
            vec![LayoutItem {
                name: item.name.clone(),
                kind: "lnk".into(),
                key: None,
                unresolved_leaf: None,
                size: None,
                modified: None,
            }],
            NativeLayout {
                points: vec![Some(Point { x: 135, y: 157 })],
                icon: 74,
                step: Point { x: 115, y: 150 },
                grid: true,
                auto: false,
            },
        )?;
        let mut images = Images::new(std::slice::from_ref(&item), false)?;
        layout.reflow(std::slice::from_ref(&item), false, &mut desktop)?;
        let pt = center(desktop.icon_frame(0).icon);
        desktop.down(pt, Mods::default());
        desktop.up(pt);
        // Zoom cancels hover. Compare identical selection states.
        desktop.leave();
        let mut canvas = Canvas::new(bounds, Background::Solid(0xff315675))?;
        images.set_badges(false);
        warm(&mut images, 1, &[74, 48, 72, 96])?;
        let draw =
            |canvas: &mut Canvas, desktop: &Desktop, images: &mut Images| -> AppResult<Image> {
                canvas.draw(desktop, images, false)?;
                Ok(crop(
                    &canvas.dib.image(),
                    Rect {
                        left: 85,
                        top: 110,
                        right: 250,
                        bottom: 333,
                    },
                ))
            };
        let plain = draw(&mut canvas, &desktop, &mut images)?;
        assert!(desktop.icon_frame(0).checkbox.is_none());
        images.set_badges(true);
        let marked = draw(&mut canvas, &desktop, &mut images)?;
        let pixels = plain
            .data
            .iter()
            .zip(&marked.data)
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            pixels >= 16,
            "generated shortcut overlay changed {pixels} pixels"
        );
        desktop.set_checkboxes(true);
        let checked = draw(&mut canvas, &desktop, &mut images)?;
        assert!(desktop.icon_frame(0).checkbox.is_some());
        assert!(checked.data != marked.data);
        images.set_badges(false);
        let only_checkbox = draw(&mut canvas, &desktop, &mut images)?;
        assert!(only_checkbox.data != checked.data);
        desktop.set_checkboxes(false);
        assert!(plain.data == draw(&mut canvas, &desktop, &mut images)?.data);
        let mut tiles = vec![plain, marked, checked, only_checkbox];
        images.set_badges(true);
        for (size, expected) in [
            (Some(IconSize::Small), 48),
            (Some(IconSize::Medium), 72),
            (Some(IconSize::Large), 96),
            (None, 74),
        ] {
            desktop.set_icon_size(size)?;
            assert_eq!(desktop.icon_frame(0).image_size, expected);
            tiles.push(draw(&mut canvas, &desktop, &mut images)?);
        }
        assert!(tiles[1].data == tiles[7].data);
        let path = dir.join("settings.png");
        row(&tiles).write(new_file(&path)?)?;
        println!(
            "settings: private STA, generated link, overlay pixels={pixels}, image={}",
            fixture::evidence(&path)
        );
        Ok(())
    })
}
