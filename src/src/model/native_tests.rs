//! Native snapshots that need the real GDI wrapping and font metrics.
use super::*;
use crate::{
    screens::{Layout, Monitor},
    text::LabelFont,
};
use LayoutAction::{Redo, Undo};

const PLAIN: Mods = Mods {
    ctrl: false,
    shift: false,
};
const CTRL: Mods = Mods {
    ctrl: true,
    shift: false,
};

fn items(n: u8) -> Vec<LayoutItem> {
    (0..n)
        .map(|id| {
            let name = format!("item-{id}");
            LayoutItem {
                key: Some(ObjectKey {
                    identity: vec![id],
                    leaf: name.as_bytes().to_vec(),
                }),
                name,
                kind: String::new(),
                unresolved_leaf: None,
                size: Some(id.into()),
                modified: Some(id.into()),
            }
        })
        .collect()
}

fn point(x: i32, y: i32) -> Point {
    Point { x, y }
}

fn native(points: Vec<Option<Point>>, grid: bool, auto: bool) -> NativeLayout {
    NativeLayout {
        points,
        icon: 74,
        step: point(115, 150),
        grid,
        auto,
    }
}

fn exact(d: &Desktop, id: usize, p: Point) {
    let f = d.icon_frame(id);
    assert_eq!(
        f.icon,
        Rect {
            left: p.x,
            top: p.y,
            right: p.x + 74,
            bottom: p.y + 74
        }
    );
    assert_eq!(d.hit(point(p.x + 37, p.y + 37)), Some(id));
}

#[test]
fn label_changes_keep_native_homes_hits_and_undo_across_mixed_dpi() -> Result<(), String> {
    use crate::text::{Font, MAX_LABEL_PT};
    let points = [point(20, 7), point(20, 157), point(480, 7), point(480, 157)];
    let rows =
        ["季度收支明细表.txt", "Next", "Meeting notes.txt", "共享"].map(|name| crate::Item {
            name: name.into(),
            source: Default::default(),
        });
    let layout = Layout {
        bounds: Rect {
            left: 0,
            top: 0,
            right: 920,
            bottom: 650,
        },
        monitors: [(0, 96), (460, 192)]
            .map(|(left, dpi)| Monitor {
                id: left.to_string(),
                dpi,
                work: Rect {
                    left,
                    top: 0,
                    right: left + 460,
                    bottom: 650,
                },
            })
            .into(),
    };
    let mut d = Desktop::listed_native(items(4), native(points.map(Some).into(), true, false))?;
    layout.reflow(&rows, true, &mut d)?;
    let system = d.frames();
    let base = d.record();
    let big = LabelFont {
        family: Some("Microsoft YaHei UI".into()),
        points: Some(MAX_LABEL_PT),
    };
    let changes =
        |d: &mut Desktop, font: &LabelFont, visible| layout.apply_labels(&rows, d, font, visible);
    changes(&mut d, &big, true)?;
    for (id, p) in points.into_iter().enumerate() {
        exact(&d, id, p);
        let f = d.icon_frame(id);
        assert_eq!(f.line_px, Font::for_label(&big, f.dpi, true)?.line_px()?);
        assert!(f.line_px > system[id].line_px);
        if id % 2 == 0 {
            let next = d.icon_frame(id + 1);
            assert!(f.clipped && !f.lines.is_empty());
            assert!(f.label.bottom + 4 <= next.icon.top);
            assert!(!f.bounds.overlaps(next.bounds));
            println!(
                "dpi={} text={:?} fit={:?} next={:?}",
                f.dpi, f.lines, f.label, next.icon
            );
        }
    }
    assert_eq!(d.record(), base);
    assert_eq!(d.revision(), 0);
    changes(&mut d, &LabelFont::default(), true)?;
    assert_eq!(d.frames(), system);

    d.set_icon_size(Some(IconSize::Small))?;
    let zoomed = d.frames();
    let record = d.record();
    let rev = d.revision();
    d.painted_caption = Some((0, zoomed[0].label));
    changes(&mut d, &big, false)?;
    assert_eq!(d.record(), record);
    assert_eq!(d.revision(), rev);
    assert!(d.caption_hit_area().is_none());
    for frame in &zoomed {
        let hidden = d.icon_frame(frame.id);
        assert_eq!(hidden.icon, frame.icon);
        assert_eq!(hidden.bounds, frame.icon);
        assert!(hidden.lines.is_empty() && !hidden.clipped);
        assert_eq!(hidden.label.left, hidden.label.right);
        assert_eq!(hidden.label.top, hidden.label.bottom);
        assert_eq!(d.hit(point(frame.label.left, frame.label.top)), None);
    }
    d.apply(Undo)?;
    for (id, p) in points.into_iter().enumerate() {
        exact(&d, id, p);
    }
    changes(&mut d, &big, true)?;
    d.apply(Redo)?;
    assert_eq!(d.record(), record);
    let map = [Some(0), Some(1), Some(2), Some(3)];
    let mut next = d.relisted(items(4), &map)?;
    layout.reflow(&rows, true, &mut next)?;
    let before = d.frames();
    d.replace(next, &map)?;
    assert_eq!(d.frames(), before);
    assert_eq!(d.label_font(), &big);
    assert!(d.labels_visible());
    changes(&mut d, &big, false)?;
    d.key(Key::Home, PLAIN);
    d.key(Key::Down, PLAIN);
    assert!(d.selection().eq([1]));
    assert!(d.icon_frame(1).checkbox.is_some());
    d.down(d.icon_frame(1).icon.middle(), PLAIN);
    d.move_to(point(720, 295));
    let ghost = d.frames().into_iter().find(|f| f.ghost).unwrap();
    assert_eq!(ghost.dpi, 192);
    assert_eq!(ghost.bounds, ghost.icon);
    assert!(ghost.lines.is_empty());
    d.cancel();
    assert!(
        changes(
            &mut d,
            &LabelFont {
                points: Some(25),
                family: None
            },
            true
        )
        .is_err()
    );
    assert_eq!(d.label_font(), &big);
    assert!(!d.labels_visible());
    Ok(())
}

fn measured_dual() -> (Layout, Vec<crate::Item>, Vec<Option<Point>>) {
    // Synthetic points at the measured 144 DPI phase, shuffled so neither
    // file order nor a compacted column walk can reconstruct the snapshot.
    let mut points = Vec::new();
    let monitors = [(0, 69), (2560, 22)].map(|(left, count)| {
        for i in 0..count {
            let k = (i * 31) % 198;
            points.push(Some(point(left + 20 + k / 9 * 115, 7 + k % 9 * 150)));
        }
        Monitor {
            id: left.to_string(),
            dpi: 144,
            work: Rect {
                left,
                top: 0,
                right: left + 2560,
                bottom: 1394,
            },
        }
    });
    let layout = Layout {
        bounds: Rect {
            left: 0,
            top: 0,
            right: 5120,
            bottom: 1440,
        },
        monitors: monitors.into(),
    };
    let rows: Vec<_> = (0..91)
        .map(|_| crate::Item {
            name: "国Ag".into(),
            source: Default::default(),
        })
        .collect();
    (layout, rows, points)
}

#[test]
fn physical_dual_screen_snapshot_uses_image_not_item_or_label() {
    let (layout, rows, points) = measured_dual();
    let mut d = Desktop::listed_native(items(91), native(points.clone(), true, false)).unwrap();
    layout.reflow(&rows, false, &mut d).unwrap();
    for (i, p) in points.into_iter().enumerate() {
        exact(&d, i, p.unwrap());
        assert_eq!(d.icon_frame(i).dpi, 144);
    }
    for id in [0, 69] {
        let f = d.icon_frame(id);
        assert_eq!(f.bounds.top, 5);
        assert_eq!(f.bounds.left, if id == 0 { 0 } else { 2560 });
        assert_eq!(f.label.top, 84);
        println!(
            "fixture id={id} image={:?}, bounds={:?}, label={:?}",
            f.icon, f.bounds, f.label
        );
    }
    println!("exact image and hit: 91/91 (69+22), step 115x150, icon 74, no compression");
}

fn check_images(d: &Desktop, px: i32, expected: impl Iterator<Item = Rect>) -> Vec<Rect> {
    let mut images = vec![];
    for (id, work) in expected.enumerate() {
        let image = d.icon_frame(id).icon;
        assert_eq!(d.screen(id).work, work, "id={id}");
        assert_eq!(
            (image.right - image.left, image.bottom - image.top),
            (px, px)
        );
        assert!(
            work.left <= image.left
                && image.right <= work.right
                && work.top <= image.top
                && image.bottom <= work.bottom,
            "id={id}, image={image:?}, work={work:?}"
        );
        assert!(
            !images.iter().any(|&r| image.overlaps(r)),
            "id={id}, image={image:?}"
        );
        assert_eq!(
            d.hit(point(image.left + px / 2, image.top + px / 2)),
            Some(id)
        );
        images.push(image);
    }
    assert_eq!(images.len(), d.frames().len());
    images
}

#[test]
fn zoom_rehomes_the_ninth_row_on_each_display_without_changing_explorer_homes() -> Result<(), String>
{
    let (layout, rows, points) = measured_dual();
    let launch = || -> Result<Desktop, String> {
        let mut d = Desktop::listed_native(items(91), native(points.clone(), true, false))?;
        layout.reflow(&rows, false, &mut d)?;
        Ok(d)
    };
    let screen = |id| layout.monitors[usize::from(id >= 69)].work;
    let mut d = launch()?;
    let system = check_images(&d, 74, (0..91).map(screen));
    assert_eq!(system[2].top, 1207);
    let mapping: Vec<_> = (0..91).map(Some).collect();
    for (size, px) in [
        (IconSize::Large, 96),
        (IconSize::Small, 48),
        (IconSize::Medium, 72),
    ] {
        d.set_icon_size(Some(size))?;
        let zoom = check_images(&d, px, (0..91).map(screen));
        let mut next = d.relisted(items(91), &mapping)?;
        layout.reflow(&rows, false, &mut next)?;
        d.replace(next, &mapping)?;
        assert_eq!(check_images(&d, px, (0..91).map(screen)), zoom);
        d.apply(Undo)?;
        assert_eq!(check_images(&d, 74, (0..91).map(screen)), system);
        d.apply(Redo)?;
        assert_eq!(check_images(&d, px, (0..91).map(screen)), zoom);
        let mut restarted = launch()?;
        restarted.set_icon_size(Some(size))?;
        assert_eq!(check_images(&restarted, px, (0..91).map(screen)), zoom);
        d.set_icon_size(None)?;
        assert_eq!(check_images(&d, 74, (0..91).map(screen)), system);
        println!(
            "91/91, {size:?}, id=2 {:?}, id=71 {:?}, F5/undo/redo/restart/system",
            zoom[2], zoom[71]
        );
    }
    Ok(())
}

#[test]
fn native_band_uses_compact_titles_and_live_focus_without_moving_the_grid() {
    let names = [
        "校外住宿文件.zip",
        "MRA-SecMRA-deconvolution.zip",
        "uiPSF-main.zip",
        "2.zip",
        "super-agent_delegate-execution.zip",
        "super-agent_delegate-execution_2.zip",
        "super-agent_delegate-execution_3.zip",
    ];
    let points = [
        point(20, 7),
        point(135, 7),
        point(250, 7),
        point(365, 7),
        point(20, 157),
        point(135, 157),
        point(250, 157),
    ];
    let rows = names.map(|name| crate::Item {
        name: name.into(),
        source: Default::default(),
    });
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 600,
        bottom: 670,
    };
    let layout = Layout {
        bounds,
        monitors: vec![Monitor {
            id: "main".into(),
            work: bounds,
            dpi: 144,
        }],
    };
    let mut d =
        Desktop::listed_native(items(7), native(points.map(Some).into(), true, false)).unwrap();
    layout.reflow(&rows, true, &mut d).unwrap();
    let from = point(1, 1);
    let end = point(480, 300);
    d.down(from, PLAIN);
    d.move_to(end);
    assert!(d.selection().eq(0..7));
    assert_eq!(d.focus(), Some(3));
    assert!(
        d.frames()
            .iter()
            .filter(|f| f.focused)
            .map(|f| f.id)
            .eq([3])
    );
    for (id, name) in names.iter().enumerate() {
        let f = d.icon_frame(id);
        exact(&d, id, points[id]);
        assert!(f.selected && f.checkbox.is_some());
        let n = if id == 0 { 2 } else { 1 };
        assert_eq!(f.lines.len(), n);
        assert_eq!(f.label.top, f.icon.bottom + 3);
        assert_eq!(f.bounds.bottom - f.bounds.top, 81 + n as i32 * f.line_px);
        let x = f.icon.left + 37;
        assert_eq!(d.hit(point(x, f.bounds.bottom - 1)), Some(id));
        assert_eq!(d.hit(point(x, f.bounds.bottom)), None);
        println!(
            "{name} bounds={}x{} label={:?} focused={}",
            f.bounds.right - f.bounds.left,
            f.bounds.bottom - f.bounds.top,
            f.label,
            f.focused
        );
    }
    d.up(end);
    assert_eq!(d.focus(), Some(3));
    d.key(Key::Left, PLAIN);
    assert_eq!(d.focus(), Some(2));
    assert_eq!(d.icon_frame(2).lines.concat(), names[2]);
    d.down(from, PLAIN);
    d.move_to(point(210, 300));
    assert_eq!(d.focus(), Some(5));
    assert_eq!(d.selection_anchor(), Some(2));
    d.key(Key::Escape, PLAIN);
    assert!(d.selection().eq([2]));
    assert_eq!(d.focus(), Some(2));
    d.down(from, CTRL);
    d.move_to(end);
    assert!(d.selection().eq([0, 1, 3, 4, 5, 6]));
    assert_eq!(d.focus(), Some(2));
    d.cancel();
    assert!(d.selection().eq([2]));
    d.down(point(234, 1), PLAIN);
    d.move_to(point(335, 125));
    assert!(d.selection().eq([2]));
    assert_eq!(d.icon_frame(2).lines.len(), 1);
    d.up(point(335, 125));
    assert_eq!(d.icon_frame(2).lines.concat(), names[2]);
    let center = d.icon_frame(4).icon.middle();
    d.down(center, PLAIN);
    d.up(center);
    let full = d.icon_frame(4);
    assert!(!full.clipped && full.lines.concat() == names[4]);
    exact(&d, 4, points[4]);
}
