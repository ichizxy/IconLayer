use super::*;
use crate::{check, model::Screen};

#[test]
fn isolated_light_patches_form_one_receipt() -> AppResult<()> {
    use crate::{
        model::board::Board,
        render::Wallpaper,
        screens::Monitor,
        shelf::{Layout, Placement, Workspace},
    };
    use std::{cell::Cell, sync::Arc};
    use ui_core::Design;

    check::menus::private(|| {
        let area = Rect {
            left: -1600,
            top: -200,
            right: 640,
            bottom: 600,
        };
        let monitor = Monitor {
            id: "test".into(),
            work: area,
            dpi: 96,
        };
        let mut desktop = Desktop::new(vec![Screen {
            id: monitor.id.clone(),
            work: area,
            physical_dpi: 96,
            dpi: 96,
            line_px: 16,
            checkboxes: false,
            labels: Vec::new(),
        }])?;
        let mut ws = Workspace::default();
        for (name, x, y) in [("A", 40, 32), ("B", 1780, 432)] {
            ws.create(
                Layout::Grid,
                name,
                Placement {
                    screen: monitor.id.clone(),
                    x,
                    y,
                    width: 380,
                    height: 310,
                },
            )?;
        }
        desktop.board = Board::new(ws, desktop.layout_items(), &[monitor], false);
        desktop.board.set_design(Design::Frost);
        desktop.sync_board();
        let mut images = Images::stock()?;
        let mut canvas = Canvas::new(area, Background::Transparent)?;
        let light = |c| Some(Arc::new(Wallpaper::new(area, 1, 1, vec![c]).unwrap()));
        assert!(canvas.set_wallpaper(light(0xff002266)));
        canvas.draw(&desktop, &mut images, false)?;
        assert!(canvas.layer_frame().patches().is_empty());
        assert!(canvas.submitted(canvas.layer_frame()));
        let mut retained = canvas.dib.pixels().to_vec();
        assert!(canvas.set_wallpaper(light(0xffff8844)));
        canvas.draw(&desktop, &mut images, false)?;
        let frame = canvas.layer_frame();
        assert_eq!(frame.patches().len(), 2);
        canvas.draw(&desktop, &mut images, false)?;
        assert_eq!(frame.patches(), canvas.layer_frame().patches());
        let stride = canvas.dib.w as usize;
        let pixels = canvas.dib.pixels();
        assert!(retained != pixels);
        assert!(try_patches(
            &frame,
            || true,
            |r| {
                for y in r.top..r.bottom {
                    let row = y as usize * stride;
                    let span = row + r.left as usize..row + r.right as usize;
                    retained[span.clone()].copy_from_slice(&pixels[span]);
                }
                true
            }
        ));
        assert!(retained == pixels);
        // A failed second ULW cannot consume the first patch. A
        // reentrant raster change must prevent the next ULW entirely.
        let calls = Cell::new(0);
        assert!(!try_patches(
            &frame,
            || true,
            |_| {
                calls.set(calls.get() + 1);
                calls.get() == 1
            }
        ));
        assert_eq!(calls.get(), 2);
        assert_eq!(canvas.layer_frame().patches(), frame.patches());
        calls.set(0);
        assert!(!try_patches(
            &frame,
            || calls.get() == 0,
            |_| {
                calls.set(calls.get() + 1);
                true
            }
        ));
        assert_eq!(calls.get(), 1);
        assert!(canvas.set_wallpaper(light(0xff224466)));
        canvas.draw(&desktop, &mut images, false)?;
        let newer = canvas.layer_frame();
        assert_eq!(newer.patches(), newer.dirty.as_slice());
        assert_eq!(newer.dirty, frame.dirty);
        assert!(!canvas.submitted(frame));
        assert!(!canvas.submitted(newer));
        assert_eq!(canvas.layer_frame().dirty, Some(area));
        assert!(canvas.layer_frame().patches().is_empty());
        Ok(())
    })
}
