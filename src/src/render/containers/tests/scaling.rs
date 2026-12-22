use super::*;
use crate::{fixture, model::NativeLayout, shelf::Edge};

#[test]
fn grid_and_free_dock_keep_native_icons_exposed_across_dpi_changes() -> AppResult<()> {
    crate::check::menus::private(|| {
        let capture = if std::env::var("ICON_LAYER_DESIGN_EXPORT").as_deref() == Ok("1") {
            fixture::project_target()?;
            let dir = fixture::fresh_dir("scaling")?;
            println!("scaling_capture={}", fixture::evidence(&dir));
            Some(dir)
        } else {
            None
        };
        // The taskbar changes height. Resize the imported images around
        // their physical centres, not around the work area's origin.
        let area = rect(0, 0, 2560, 1440);
        let mut m = monitor(rect(0, 0, 2560, 1394), 144);
        let names = [
            "海岸", "日落", "山林", "资料", "计划", "相册", "预算", "随笔", "记录", "行程", "设计",
            "项目", "归档", "地图", "日程", "工作", "清单", "笔记",
        ];
        let mut points = vec![None; names.len()];
        points[0] = Some(Point { x: 632, y: 485 });
        points[1] = Some(Point { x: 747, y: 485 });
        let native = NativeLayout {
            points,
            icon: 74,
            step: Point { x: 115, y: 150 },
            grid: true,
            auto: false,
        };
        let mut d = Desktop::listed_native(sample_items(&names), native)?;
        d.reflow(vec![sample_screen(&m, &names)])?;
        let mut ws = Workspace::default();
        let grid = ws.create(Layout::Grid, "收纳盒", placement(&m, 618, 122, 719, 418))?;
        let dock = ws.create(Layout::Dock, "Dock", placement(&m, 533, 772, 556, 117))?;
        let style = &mut ws.panel_mut(dock).unwrap().style;
        style.edge = Edge::Free;
        style.fit_content = false;
        for (panel, ids) in [(grid, 2..12), (dock, 12..names.len())] {
            let tab = ws.panel(panel).unwrap().active;
            ws.move_items(d.layout_items(), &ids.collect::<Vec<_>>(), Some(tab), 0)?;
        }
        d.install_board(ws, std::slice::from_ref(&m), false);
        let mut canvas = Canvas::new(area, Background::Preview)?;
        let mut images = Images::stock()?;
        let art = [2, 6, 8].map(fixture::landscape);
        let mut original = None;
        for (step, dpi, height) in [("150", 144, 1394), ("100", 96, 1410), ("return", 144, 1394)] {
            if step != "150" {
                m.dpi = dpi;
                m.work.bottom = height;
                d.reflow(vec![sample_screen(&m, &names)])?;
            }
            for (id, index) in [(0, 0), (1, 1), (2, 2), (5, 0), (10, 1), (12, 1), (15, 2)] {
                images.cache_sample(id, d.icon_frame(id).image_size, &art[index]);
            }
            canvas.draw(&d, &mut images, true)?;
            if let Some(dir) = &capture {
                canvas.dib.image().save(&dir.join(format!("{step}.png")))?;
            }
            let frames = d.board.frames();
            let (box_rect, dock_rect) = (frames[0].bounds, frames[1].bounds);
            println!("{step}: grid={box_rect:?} dock={dock_rect:?}");
            assert_eq!((w(box_rect), h(box_rect)), (dp(dpi, 719), dp(dpi, 418)));
            assert_eq!((w(dock_rect), h(dock_rect)), (dp(dpi, 556), dp(dpi, 117)));
            let size = if dpi == 96 { 49 } else { 74 };
            for (id, x) in [(0, 669), (1, 784)] {
                let frame = d.icon_frame(id);
                let icon = frame.icon;
                assert_eq!(frame.image_size, size);
                assert_eq!(icon, rect(x - size / 2, 522 - size / 2, size, size));
                assert!(
                    !icon.overlaps(box_rect) && !icon.overlaps(dock_rect),
                    "{step}: {icon:?}"
                );
            }
            // Cover the desktop, grid and dock through the same input and
            // paint paths, not just the panel geometry.
            for (id, index) in [(0, 0), (1, 1), (2, 2), (12, 1)] {
                let p = center(d.icon_frame(id).icon);
                assert_eq!(d.hit(p), Some(id), "{step}: {p:?}");
                let image = &art[index];
                assert_eq!(
                    canvas.dib.pixels()[(p.y * w(area) + p.x) as usize],
                    image.data[((image.h / 2) * image.w + image.w / 2) as usize],
                    "{step}: painted icon {id}"
                );
            }
            // Preserve the box's work-relative center and the free dock's
            // horizontal center and 40 DIP bottom clearance, within rounding.
            assert!(center(box_rect).x.abs_diff(1466) <= 2);
            assert!(center(box_rect).y.abs_diff(496 * height / 1394) <= 2);
            assert!(center(dock_rect).x.abs_diff(1217) <= 2);
            assert!((height - dock_rect.bottom).abs_diff(dp(dpi, 40)) <= 2);
            if step == "150" {
                original = Some(canvas.dib.image());
            } else if step == "return" {
                assert!(canvas.dib.pixels() == original.as_ref().unwrap().data);
            }
        }
        Ok(())
    })
}
