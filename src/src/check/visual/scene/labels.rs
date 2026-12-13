//! Real Shell icons for generated objects on a synthetic native grid. All
//! variants use one live incremental canvas and the same unmodified model.
use super::*;
use crate::{
    model::{LayoutItem, NativeLayout},
    render::LabelStyle::{Dark, Light, Native},
};

fn fixture_desktop(dir: &Path, bounds: Rect) -> AppResult<(Desktop, Images)> {
    let mut items = Vec::new();
    let mut rows = Vec::new();
    let mut points = Vec::new();
    for name in ["图集", "项目手记.txt", fixture::LONG, "Q4.txt", "参考资料"] {
        let path = dir.join(name);
        if name.ends_with(".txt") {
            new_file(&path)?;
        } else {
            std::fs::create_dir(&path).map_err(|e| e.to_string())?;
        }
        let i = items.len() as i32;
        points.push(Some(Point {
            x: 28 + 115 * (i % 3),
            y: 20 + 150 * (i / 3),
        }));
        items.push(Item {
            name: name.into(),
            source: path.into(),
        });
        rows.push(LayoutItem {
            name: name.into(),
            kind: String::new(),
            key: None,
            unresolved_leaf: None,
            size: None,
            modified: None,
        });
    }
    let mut desktop = Desktop::listed_native(
        rows,
        NativeLayout {
            points,
            icon: 74,
            step: Point { x: 115, y: 150 },
            grid: true,
            auto: false,
        },
    )?;
    Layout {
        bounds,
        monitors: vec![Monitor {
            id: "labels".into(),
            work: bounds,
            dpi: 144,
        }],
    }
    .reflow(&items, true, &mut desktop)?;
    let mut images = Images::new(&items, false)?;
    warm(&mut images, items.len(), &[74])?;
    Ok((desktop, images))
}

#[test]
fn native_grid_labels_style_switch_selection_marquee_and_drag() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = fixture::fresh_dir("settings-labels")?;
        println!(
            "labels: {} @144dpi, native / light / dark",
            fixture::evidence(&dir)
        );
        let bounds = rect(361, 330);
        let (mut desktop, mut images) = fixture_desktop(&dir, bounds)?;
        let mut canvas = Canvas::new(bounds, Background::Transparent)?;
        assert_eq!(canvas.label_style, Native);
        let mut compare = |desktop: &Desktop, name: &str, hc: bool| -> AppResult<()> {
            let frames = desktop.frames();
            let mut tiles = Vec::new();
            let mut native = None;
            canvas.contrast = hc.then_some(HC);
            for style in [Native, Light, Dark, Native] {
                canvas.label_style = style;
                canvas.draw(desktop, &mut images, true)?;
                canvas.check_patches(desktop, &images, true, &[bounds])?;
                let raw = canvas.dib.image();
                if let Some(ref baseline) = native {
                    if hc || style == Native {
                        assert!(raw.data == *baseline, "{name} native pixels changed");
                    } else {
                        assert!(raw.data != *baseline, "{name} style was ignored");
                    }
                    if style == Native {
                        break;
                    }
                } else {
                    native = Some(raw.data);
                }
                let (pattern, delta) = composite(&mut canvas, Paper::Pattern)?;
                assert!(delta <= 2);
                if matches!(name, "compact" | "selected") && style != Native {
                    let (clear, id) = legibility(&pattern, desktop)?;
                    println!("{name} {style:?}: weakest item {id}, local 3:1 = {clear}%");
                    assert!(clear >= 75);
                }
                tiles.push(pattern);
            }
            assert_eq!(desktop.frames(), frames);
            if name == "compact" {
                let short = desktop.icon_frame(0);
                let y = center(short.label).y;
                let n = (short.bounds.left..short.bounds.right)
                    .filter(|x| {
                        let p = (y * bounds.right + x) as usize;
                        tiles[1].data[p] != tiles[2].data[p]
                    })
                    .count();
                assert!(
                    n > width(short.label) as usize && n < width(short.bounds) as usize * 2 / 3
                );
                println!(
                    "short backing width={n}, cell width={}",
                    width(short.bounds)
                );
                for f in &frames {
                    for other in &tiles[1..] {
                        assert!(crop(other, f.icon).data == crop(&tiles[0], f.icon).data);
                    }
                }
            }
            row(&tiles).write(new_file(&dir.join(format!("{name}.png")))?)
        };
        assert!(desktop.icon_frame(2).clipped);
        compare(&desktop, "compact", false)?;
        desktop.select_item(2);
        let expanded = desktop.icon_frame(2);
        assert_eq!(expanded.lines.concat(), fixture::LONG);
        assert!(expanded.lines.len() > 2);
        compare(&desktop, "selected", false)?;
        assert_eq!(desktop.hit(center(expanded.label)), Some(2));
        compare(&desktop, "high-contrast", true)?;
        desktop.down(Point { x: 355, y: 320 }, Mods::default());
        desktop.move_to(Point { x: 20, y: 35 });
        assert!(desktop.marquee().is_some() && desktop.selection().count() == 5);
        compare(&desktop, "marquee", false)?;
        desktop.cancel();
        desktop.down(center(desktop.icon_frame(0).icon), Mods::default());
        desktop.move_to(Point { x: 293, y: 201 });
        assert!(desktop.frames().iter().any(|f| f.ghost));
        compare(&desktop, "drag", false)?;
        canvas.label_style = Dark;
        canvas.draw(&desktop, &mut images, true)?;
        desktop.move_to(Point { x: 289, y: 199 });
        canvas.draw(&desktop, &mut images, true)?;
        canvas.check_patches(&desktop, &images, true, &[bounds])?;
        desktop.cancel();
        canvas.draw(&desktop, &mut images, true)?;
        canvas.check_patches(&desktop, &images, true, &[bounds])?;
        Ok(())
    })
}
