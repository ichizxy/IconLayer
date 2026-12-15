//! Pixel replay of real captures. ICON_LAYER_GLASS_EXPORT=1 also writes the
//! intermediate DIBs (never screen pixels) into a fresh target directory.
use super::*;

#[test]
fn liquid_gestures_match_fresh_canvas() -> AppResult<()> {
    crate::check::menus::private(|| {
        let export = std::env::var("ICON_LAYER_GLASS_EXPORT").as_deref() == Ok("1");
        let root = if export {
            crate::fixture::project_target()?;
            let dir = crate::fixture::fresh_dir("glass")?;
            println!("glass_capture={}", crate::fixture::evidence(&dir));
            Some(dir)
        } else {
            None
        };
        let area = rect(-100, -60, 1024, 600);
        let ms = [monitor(area, 120)];
        let place = |x, y| placement(&ms[0], x, y, 234, 182);
        let mut images = Images::stock()?;
        let mut incremental = Canvas::new(area, Background::Preview)?;
        let mut full = Canvas::new(area, Background::Preview)?;
        let mut transparent = Canvas::new(area, Background::Transparent)?;
        let mut record = |name: &str, d: &Desktop| -> AppResult<()> {
            incremental.draw(d, &mut images, true)?;
            full.previous = None;
            full.draw(d, &mut images, true)?;
            assert!(incremental.dib.pixels() == full.dib.pixels(), "{name}");
            transparent.draw(d, &mut images, true)?;
            transparent.check_patches(d, &images, true, &[area])?;
            if let Some(dir) = &root {
                let path = dir.join(format!("{name}.png"));
                let file = std::fs::File::create_new(path).map_err(|e| e.to_string())?;
                incremental.dib.image().write(file)?;
            }
            Ok(())
        };
        let mut ws = Workspace::default();
        let mut d = sample(&ms, &[])?;
        for (i, (mat, name)) in [
            (Material::Glass, "玻璃"),
            (Material::Mist, "雾面"),
            (Material::Solid, "纯色"),
        ]
        .into_iter()
        .enumerate()
        {
            for dark in [false, true] {
                let id = ws.create(
                    Layout::Grid,
                    name,
                    place(28 + 264 * i as i32, if dark { 255 } else { 44 }),
                )?;
                let style = &mut ws.panel_mut(id).unwrap().style;
                style.material = mat;
                style.dark = dark;
            }
        }
        d.board = Board::new(ws, &[], &ms, true);
        record("materials", &d)?;

        let mut d = sample(&ms, &["照片", "日程", "提案", "调研", "归档"])?;
        let mut ws = Workspace::default();
        let a = ws.create(Layout::Grid, "项目", place(48, 168))?;
        let b = ws.create(Layout::Grid, "收藏", place(530, 125))?;
        ws.panel_mut(b).unwrap().style.dark = true;
        let tab = ws.add_tab(a, "影像")?;
        ws.move_items(d.layout_items(), &[0, 1], Some(tab), 0)?;
        ws.move_items(
            d.layout_items(),
            &[2, 3, 4],
            Some(ws.panel(b).unwrap().active),
            0,
        )?;
        d.board = Board::new(ws, d.layout_items(), &ms, true);
        let start = center(d.board.frames()[0].tabs[1].bounds);
        let end = center(d.board.frames()[1].grip);
        record("00", &d)?;
        assert!(d.board.down(start));
        for (name, y) in [
            ("01", -22),
            ("02", -52),
            ("03", -72),
            ("04", -100),
            ("05", -52),
        ] {
            d.board.move_to(Point {
                x: start.x + 10,
                y: start.y + y,
            });
            record(name, &d)?;
        }
        for (name, y) in [("06", -76), ("07", -50), ("08", 0)] {
            d.board.move_to(Point {
                x: end.x,
                y: end.y + y,
            });
            record(name, &d)?;
        }
        assert_eq!(d.board.hint().unwrap().kind, HintKind::Merge);
        d.board.up(end)?;
        for (name, ms) in [("09", 0), ("10", 35), ("11", 42), ("12", 250)] {
            d.board.tick(Duration::from_millis(ms));
            record(name, &d)?;
        }
        let merged = d.board.frames().last().unwrap();
        let from = center(merged.tabs.iter().find(|t| t.id == tab).unwrap().bounds);
        let detached = Point { x: 350, y: 248 };
        assert!(d.board.down(from));
        d.board.move_to(detached);
        record("13", &d)?;
        d.board.up(detached)?;
        for (name, ms) in [("14", 0), ("15", 35), ("16", 42), ("17", 250)] {
            d.board.tick(Duration::from_millis(ms));
            record(name, &d)?;
        }
        let origin = center(d.board.frames().last().unwrap().title.unwrap());
        assert!(d.board.down(origin));
        for (name, y) in [("18", 76), ("19", 51), ("20", 0)] {
            d.board.move_to(Point {
                x: end.x,
                y: end.y + y,
            });
            record(name, &d)?;
        }
        d.board.up(end)?;
        for (name, ms) in [("21", 0), ("22", 35), ("23", 42), ("24", 250)] {
            d.board.tick(Duration::from_millis(ms));
            record(name, &d)?;
        }
        assert!(!d.board.animating());
        Ok(())
    })
}
