use super::*;
use crate::fixture;

#[test]
fn broad_lens_draws_the_hit_item_on_top_when_pixel_sizes_tie() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(0, 0, 240, 108);
        let ms = [monitor(area, 96)];
        let mut d = sample(&ms, &["红", "蓝"])?;
        let mut ws = Workspace::default();
        let dock = ws.create(Layout::Dock, "应用", placement(&ms[0], 48, 0, 144, 84))?;
        let p = ws.panel_mut(dock).unwrap();
        p.style.icon_size = 16;
        p.style.gap = 0;
        p.style.zoom = 200;
        p.style.lens_radius = 400;
        p.style.lens_lift = 0;
        p.style.hover_ms = 0;
        p.style.hover_labels = false;
        let tab = p.active;
        ws.move_items(d.layout_items(), &[0, 1], Some(tab), 0)?;
        d.install_board(ws, &ms, true);
        let points = [0, 1].map(|i| center(d.board.slot(i).unwrap().icon));
        let colors = [0xffd14251, 0xff2264e0];
        let mut images = Images::stock()?;
        for (i, color) in colors.into_iter().enumerate() {
            images.cache_sample(
                i,
                48,
                &Image {
                    w: 1,
                    h: 1,
                    data: vec![color],
                },
            );
        }
        let mut canvas = Canvas::new(area, Background::Transparent)?;
        for i in [0, 1, 0] {
            let point = points[i];
            d.move_to(point);
            canvas.draw(&d, &mut images, true)?;
            assert_eq!(d.hit(point), Some(i));
            assert_eq!(
                canvas.dib.pixels()[(point.y * w(area) + point.x) as usize],
                colors[i]
            );
            canvas.check_patches(&d, &images, true, &[area])?;
        }
        Ok(())
    })
}

#[test]
fn tall_dock_lift_tooltip_and_partial_scroll_match_clean_frames() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = if std::env::var("ICON_LAYER_DESIGN_EXPORT").as_deref() == Ok("1") {
            fixture::project_target()?;
            let dir = fixture::fresh_dir("dock")?;
            println!("dock_capture={}", fixture::evidence(&dir));
            Some(dir)
        } else {
            None
        };
        let area = rect(-240, -32, 680, 320);
        let ms = [monitor(area, 120)];
        let names = [
            "项目",
            "Google Chrome",
            "海岸",
            "预算清单",
            "工作",
            "相册",
            "随记",
            "归档",
            "工程",
            "日程",
        ];
        let mut d = sample(&ms, &names)?;
        let mut ws = Workspace::default();
        let id = ws.create(Layout::Dock, "常用", placement(&ms[0], 54, 0, 436, 162))?;
        let p = ws.panel_mut(id).unwrap();
        p.style.labels = true;
        p.style.hover_labels = false;
        p.style.fit_content = false;
        p.style.zoom = 80;
        let tab = p.active;
        ws.move_items(
            d.layout_items(),
            &(0..names.len()).collect::<Vec<_>>(),
            Some(tab),
            0,
        )?;
        d.install_board(ws.clone(), &ms, false);
        d.board.set_design(Design::Day);
        let size = d.board.slot(1).unwrap().image_size;
        let mut images = Images::copy_sample_folder(0, size)?;
        let folder = images.peek(0, size).clone();
        let app = Image {
            w: size,
            h: size,
            data: (0..size * size)
                .map(|i| crate::app_icon::pixel(i % size, i / size, size))
                .collect(),
        };
        images.cache_sample(1, size, &app);
        images.cache_sample(2, size, &fixture::landscape(2));
        images.cache_sample(4, size, &folder);
        images.cache_sample(5, size, &fixture::landscape(6));
        images.cache_sample(7, size, &folder);
        let mut canvas = Canvas::new(area, Background::Preview)?;
        let mut fresh = Canvas::new(area, Background::Preview)?;
        let mut record = |name: &str, d: &Desktop| -> AppResult<Option<Rect>> {
            canvas.draw(d, &mut images, true)?;
            fresh.previous = None;
            fresh.draw(d, &mut images, true)?;
            assert!(canvas.dib.pixels() == fresh.dib.pixels(), "{name}");
            if let Some(dir) = &root {
                canvas.dib.image().save(&dir.join(format!("{name}.png")))?;
            }
            Ok(canvas
                .previous
                .as_ref()
                .unwrap()
                .panels
                .tooltip
                .as_ref()
                .map(|t| t.bounds))
        };
        d.select_item(1);
        let f = &d.board.frames()[0];
        let s = f.slots[1];
        let ring = Palette::for_panel(f, None).focus_ring(f, &s);
        assert_eq!(w(ring), h(ring));
        assert!(h(s.bounds) > 2 * h(ring));
        assert!(ring.bottom <= s.label.unwrap().top);
        assert_eq!(record("tall", &d)?, None);

        let style = &mut ws.panel_mut(id).unwrap().style;
        style.fit_content = true;
        style.labels = false;
        style.hover_labels = true;
        d.install_board(ws, &ms, false);
        let rest = *d.board.slot(1).unwrap();
        d.move_to(center(rest.icon));
        let f = &d.board.frames()[0];
        assert_eq!(f.slots[1].bounds, rest.bounds);
        assert!(f.slots[1].icon.top < f.bounds.top);
        let tip = record("hover", &d)?.expect("full name above lifted icon");
        assert_eq!(tip.intersection(area), Some(tip));
        assert!(tip.bottom <= f.slots[1].icon.top);
        assert_ne!(d.hit(center(tip)), Some(1));
        let target = center(f.slots[4].icon);
        d.down(center(rest.icon), Default::default());
        d.move_to(target);
        assert!(d.dragging());
        assert_eq!(d.board.hint().unwrap().kind, HintKind::Insert);
        assert_eq!(record("drag", &d)?, None);
        d.cancel();
        d.leave();
        assert_eq!(record("leave", &d)?, None);

        assert!(d.board.wheel_delta(center(rest.icon), -180));
        d.sync_board();
        let f = &d.board.frames()[0];
        let first = f.slots[0].icon;
        let clip = f.viewport().unwrap();
        assert_eq!(f.slots[0].id, 1);
        assert!(first.left < clip.left && first.right > clip.left);
        assert_eq!(record("scroll", &d)?, None);
        let row = (first.top + h(first) * 5 / 8 - area.top) * w(area);
        let at = |x| (row + x - area.left) as usize;
        let pixels = canvas.dib.pixels();
        // The white monitor glyph spans the middle of the original image;
        // no white may leak into the gutter or be squeezed to fit the crop.
        assert_eq!(pixels[at(clip.left)], 0xffffffff);
        assert_ne!(pixels[at(clip.left - 1)], 0xffffffff);
        Ok(())
    })
}
