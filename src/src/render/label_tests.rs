//! Stock glyphs only, on a private desktop. Exercise the retained surface
//! and compare the complete result to a fresh render at each transition.
use super::*;
use crate::{
    Item,
    model::{LayoutItem, Mods, NativeLayout, Point},
    screens::{Layout, Monitor},
    text::LabelFont,
};

fn panel(right: i32, bottom: i32) -> Layout {
    let bounds = Rect {
        left: 0,
        top: 0,
        right,
        bottom,
    };
    Layout {
        bounds,
        monitors: vec![Monitor {
            id: "labels".into(),
            work: bounds,
            dpi: 144,
        }],
    }
}

fn item(name: &str) -> Item {
    Item {
        name: name.into(),
        source: Default::default(),
    }
}

fn draw(canvas: &mut Canvas, desktop: &Desktop, images: &mut Images) -> AppResult<Image> {
    canvas.draw(desktop, images, true)?;
    canvas.check_patches(desktop, images, true, &[canvas.bounds])?;
    Ok(canvas.dib.image())
}

fn only_icons(image: &Image, desktop: &Desktop) {
    let frames = desktop.frames();
    for (i, &pixel) in image.data.iter().enumerate() {
        if pixel == 0x01000000 {
            continue;
        }
        let p = Point {
            x: i as i32 % image.w,
            y: i as i32 / image.w,
        };
        assert!(
            frames.iter().any(|f| f.icon.contains(p)),
            "unexpected ink at {p:?}"
        );
    }
}

const SAMPLE: [&str; 8] = [
    "春日",
    "Mira",
    "项目手记.txt",
    "Readme",
    "夏日.png",
    "Q4",
    "年终报告",
    "Notes",
];

fn native_grid(layout: &Layout, items: &[Item]) -> AppResult<Desktop> {
    let rows = items
        .iter()
        .map(|item| LayoutItem {
            key: None,
            unresolved_leaf: None,
            name: item.name.clone(),
            kind: String::new(),
            modified: None,
            size: None,
        })
        .collect();
    let mut d = Desktop::listed_native(
        rows,
        NativeLayout {
            points: (0..items.len() as i32)
                .map(|i| {
                    Some(Point {
                        x: 20 + i % 4 * 115,
                        y: 7 + i / 4 * 150,
                    })
                })
                .collect(),
            icon: 74,
            step: Point { x: 115, y: 150 },
            grid: true,
            auto: false,
        },
    )?;
    layout.reflow(items, true, &mut d)?;
    Ok(d)
}

fn save(mut frame: Image, path: &std::path::Path) -> AppResult<()> {
    for p in &mut frame.data {
        *p = over(0xff193553, *p);
    }
    frame.save(path)
}

#[test]
fn native_label_pixels_hide_restore_drag_and_high_contrast() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::private(|| {
        let dir = crate::fixture::fresh_dir("font-labels")?;
        println!("Evidence: {}", crate::fixture::evidence(&dir));
        let layout = panel(460, 315);
        let items = SAMPLE.map(item);
        let mut d = native_grid(&layout, &items)?;
        let mut canvas = Canvas::new(layout.bounds, Background::Transparent)?;
        let mut images = Images::stock()?;
        let save = |frame, name: &str| save(frame, &dir.join(name));
        let initial = draw(&mut canvas, &d, &mut images)?;
        save(initial.clone(), "system.png")?;
        let mut spec = LabelFont {
            family: Some("Consolas".into()),
            points: Some(13),
        };
        layout.apply_labels(&items, &mut d, &spec, true)?;
        let changed = draw(&mut canvas, &d, &mut images)?;
        assert!(changed.data != initial.data);
        save(changed, "consolas-13.png")?;
        spec = LabelFont {
            family: Some("Microsoft YaHei UI".into()),
            points: Some(24),
        };
        layout.apply_labels(&items, &mut d, &spec, true)?;
        save(draw(&mut canvas, &d, &mut images)?, "large.png")?;
        for style in [LabelStyle::Native, LabelStyle::Light, LabelStyle::Dark] {
            canvas.label_style = style;
            let before = draw(&mut canvas, &d, &mut images)?;
            layout.apply_labels(&items, &mut d, &spec, false)?;
            let hidden = draw(&mut canvas, &d, &mut images)?;
            only_icons(&hidden, &d);
            if style == LabelStyle::Dark {
                save(before.clone(), "large-dark.png")?;
                save(hidden, "hidden.png")?;
            }
            layout.apply_labels(&items, &mut d, &spec, true)?;
            assert!(draw(&mut canvas, &d, &mut images)?.data == before.data);
        }
        canvas.label_style = LabelStyle::Native;
        layout.apply_labels(&items, &mut d, &LabelFont::default(), true)?;
        assert!(draw(&mut canvas, &d, &mut images)?.data == initial.data);
        layout.apply_labels(&items, &mut d, &spec, true)?;
        d.down(Point { x: 57, y: 44 }, Mods::default());
        d.move_to(Point { x: 236, y: 145 });
        assert!(d.frames().iter().any(|f| f.ghost && !f.lines.is_empty()));
        draw(&mut canvas, &d, &mut images)?;
        canvas.contrast = Some(Contrast {
            window: 0xff000000,
            text: 0xffffffff,
            highlight: 0xffffff00,
            active_text: 0xff000000,
        });
        draw(&mut canvas, &d, &mut images)?;
        layout.apply_labels(&items, &mut d, &spec, false)?;
        only_icons(&draw(&mut canvas, &d, &mut images)?, &d);
        d.cancel();
        only_icons(&draw(&mut canvas, &d, &mut images)?, &d);
        Ok(())
    })
}

#[test]
fn compact_last_row_stays_below_its_icon_and_hit_stays_on_its_own_row() -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::private(|| {
        let dir = crate::fixture::fresh_dir("font-edge")?;
        println!("Evidence: {}", crate::fixture::evidence(&dir));
        let layout = panel(460, 280);
        let mut items = SAMPLE.map(item);
        items[6].name.push_str("修订版");
        let mut d = native_grid(&layout, &items)?;
        let mut canvas = Canvas::new(layout.bounds, Background::Transparent)?;
        let mut images = Images::stock()?;
        let initial = d.frames();
        for pt in [24, 12] {
            let spec = LabelFont {
                family: None,
                points: Some(pt),
            };
            layout.apply_labels(&items, &mut d, &spec, true)?;
            let frame = draw(&mut canvas, &d, &mut images)?;
            save(frame, &dir.join(format!("edge-{pt}.png")))?;
            let probe = Point { x: 172, y: 110 };
            let last = d.icon_frame(6);
            println!(
                "{pt}pt line={} Mira={:?} Q4={:?} probe={:?} last={:?} clipped={}",
                last.line_px,
                d.icon_frame(1).label,
                d.icon_frame(5).label,
                d.hit(probe),
                last.label,
                last.clipped,
            );
            assert_eq!(d.hit(probe), Some(1));
            for f in d.frames() {
                let r = f.label;
                let middle = Point {
                    x: (r.left + r.right) / 2,
                    y: (r.top + r.bottom) / 2,
                };
                assert_eq!(f.icon, initial[f.id].icon);
                assert!(r.top >= f.icon.bottom && r.top < r.bottom);
                assert_eq!(d.hit(middle), Some(f.id));
                let end = if f.id < 4 {
                    d.icon_frame(f.id + 4).bounds.top
                } else {
                    layout.bounds.bottom
                };
                assert!(f.bounds.bottom <= end && r.bottom + 4 <= end);
            }
            assert!(last.clipped && last.lines.len() == 1);
            if pt == 12 {
                assert_eq!(last.label.bottom - last.label.top, last.line_px);
            }
        }
        d.select_item(6);
        let expanded = d.icon_frame(6);
        assert!(expanded.label.top < expanded.icon.top);
        assert_eq!(expanded.lines.concat(), items[6].name);
        Ok(())
    })
}

#[test]
fn same_geometry_face_switch_invalidates_pixels_and_compressed_caption() -> AppResult<()> {
    crate::check::menus::private(|| {
        let layout = panel(260, 270);
        let items = vec![item("Mira"); 9];
        let mut d = Desktop::default();
        layout.reflow(&items, false, &mut d)?;
        let dpi = d.screen(0).dpi;
        assert!(dpi < d.screen(0).physical_dpi);
        let icons = |d: &Desktop| d.frames().into_iter().map(|f| f.icon).collect::<Vec<_>>();
        let original = icons(&d);
        let mut canvas = Canvas::new(layout.bounds, Background::Transparent)?;
        let mut images = Images::stock()?;
        // Different Windows builds can round text metrics differently.
        // Deliberately choose two installed faces with identical line boxes.
        let mut seen = HashMap::new();
        let (one, two) = [
            "Arial",
            "Times New Roman",
            "Calibri",
            "Consolas",
            "Segoe UI",
            "Courier New",
        ]
        .into_iter()
        .find_map(|face| {
            let spec = LabelFont {
                family: Some(face.into()),
                points: Some(12),
            };
            let height = text::Font::for_label(&spec, dpi, false)
                .ok()?
                .line_px()
                .ok()?;
            seen.insert(height, spec.clone())
                .map(|previous| (previous, spec))
        })
        .expect("two equal-height Windows fonts");
        layout.apply_labels(&items, &mut d, &one, true)?;
        let before = d.frames();
        let first = draw(&mut canvas, &d, &mut images)?;
        layout.apply_labels(&items, &mut d, &two, true)?;
        assert_eq!(d.frames(), before);
        assert!(draw(&mut canvas, &d, &mut images)?.data != first.data);
        println!("Same frames at {dpi} dpi: {one:?} -> {two:?}, different ink");
        layout.reflow(&items, false, &mut d)?;
        assert_eq!(icons(&d), original);
        d.select_item(0);
        let visible = draw(&mut canvas, &d, &mut images)?;
        let caption = canvas.caption().expect("expanded name");
        let rect = caption.rect;
        assert_eq!(
            rect.bottom - rect.top,
            text::Font::for_label(&two, caption.dpi, false)?.line_px()? + 4
        );
        d.painted_caption = Some((0, rect));
        assert!(d.caption_hit_area().is_some());
        layout.apply_labels(&items, &mut d, &two, false)?;
        assert!(d.caption_hit_area().is_none());
        only_icons(&draw(&mut canvas, &d, &mut images)?, &d);
        assert!(canvas.caption().is_none());
        layout.apply_labels(&items, &mut d, &two, true)?;
        assert!(draw(&mut canvas, &d, &mut images)?.data == visible.data);
        Ok(())
    })
}
