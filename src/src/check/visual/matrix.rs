//! Full-size DIBs at generated mixed-DPI topologies, plus the same gesture
//! mapped to actual monitor work areas. Never read a screen DC.
use super::*;
use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint},
};

const DISPLAYS: [(i32, i32); 3] = [(1920, 1080), (2560, 1440), (3840, 2160)];
const MOVED: [usize; 2] = [LINK, PHOTO];

fn generated(index: usize, scale: usize) -> Layout {
    let (w, h) = DISPLAYS[index];
    let (w2, h2) = DISPLAYS[(index + 2) % 3];
    let left = Rect {
        left: -w2,
        top: 0,
        right: 0,
        bottom: h2,
    };
    Layout {
        bounds: Rect {
            left: -w2,
            top: 0,
            right: w,
            bottom: h.max(h2),
        },
        monitors: vec![
            Monitor {
                id: "source".into(),
                work: rect(w, h),
                dpi: DPI[scale],
            },
            Monitor {
                id: "destination".into(),
                work: left,
                dpi: [192, 144, 168, 120, 96][scale],
            },
        ],
    }
}

fn inside(r: Rect, area: Rect) -> bool {
    r.left >= area.left && r.top >= area.top && r.right <= area.right && r.bottom <= area.bottom
}

fn geometry(desktop: &Desktop, f: &Frame, monitor: &Monitor) -> bool {
    let px = monitor.dpi.div_ceil(2) as i32;
    let b = f.bounds;
    let top = Point {
        x: b.left,
        y: b.top,
    };
    let end = Point {
        x: b.right - 1,
        y: b.bottom - 1,
    };
    let hit = [center(f.icon), center(f.label), top, end]
        .into_iter()
        .all(|p| {
            if f.ghost {
                desktop.hit(p).is_none()
            } else {
                desktop.hit(p) == Some(f.id)
            }
        });
    let outside = [
        Point {
            x: b.left - 1,
            ..top
        },
        Point { x: b.right, ..end },
        Point {
            y: b.top - 1,
            ..top
        },
        Point { y: b.bottom, ..end },
    ]
    .into_iter()
    .all(|p| desktop.hit(p) != Some(f.id));
    inside(b, monitor.work)
        && inside(f.icon, b)
        && inside(f.label, b)
        && f.dpi == monitor.dpi
        && width(f.icon) == px
        && height(f.icon) == px
        && hit
        && outside
}

// Measure non-background pixels, not just the rectangle we requested.
#[derive(Debug)]
struct Ink {
    w: i32,
    h: i32,
    peak: u32,
}
impl Ink {
    fn visible(&self, f: &Frame) -> bool {
        self.w * 2 >= width(f.icon)
            && self.h * 2 >= height(f.icon)
            && if f.ghost {
                (146..=150).contains(&self.peak)
            } else {
                self.peak >= 240
            }
    }
}
fn ink(canvas: &mut Canvas, f: &Frame) -> Ink {
    let bounds = canvas.bounds;
    let data = canvas.dib.pixels();
    let r = f.icon;
    let (mut l, mut t, mut right, mut bottom, mut peak) = (r.right, r.bottom, r.left, r.top, 0);
    for y in r.top..r.bottom {
        for x in r.left..r.right {
            let i = ((y - bounds.top) * width(bounds) + x - bounds.left) as usize;
            let alpha = data[i] >> 24;
            peak = peak.max(alpha);
            if alpha >= 96 {
                l = l.min(x);
                right = right.max(x + 1);
                t = t.min(y);
                bottom = bottom.max(y + 1);
            }
        }
    }
    Ink {
        w: (right - l).max(0),
        h: (bottom - t).max(0),
        peak,
    }
}

fn dark(p: &mut u32) {
    *p = crate::pixels::over(0xff132235, *p);
}

fn full(report: &Report, canvas: &mut Canvas, case: &str, stage: &str) -> AppResult<()> {
    let mut image = canvas.dib.image();
    image.data.iter_mut().for_each(dark);
    report.save(&format!("{case}-{stage}.png"), &image)
}

fn tile(canvas: &mut Canvas, f: &Frame) -> Image {
    let r = f.bounds;
    let area = canvas.bounds;
    let data = canvas.dib.pixels();
    let mut tile = Image {
        w: width(r),
        h: height(r),
        data: vec![],
    };
    for y in r.top..r.bottom {
        let i = ((y - area.top) * width(area) + r.left - area.left) as usize;
        tile.data.extend_from_slice(&data[i..i + width(r) as usize]);
    }
    tile.data.iter_mut().for_each(dark);
    tile
}

fn physical_cross(a: Point, b: Point) -> bool {
    let monitor =
        |p: Point| unsafe { MonitorFromPoint(POINT { x: p.x, y: p.y }, MONITOR_DEFAULTTONULL) };
    let (first, last) = (monitor(a), monitor(b));
    !first.is_invalid() && !last.is_invalid() && first != last
}

fn drag(
    report: &mut Report,
    items: &[Item],
    images: &mut Images,
    layout: &Layout,
    physical: bool,
    retain_full: bool,
) -> AppResult<()> {
    let from = &layout.monitors[0];
    let to = &layout.monitors[1];
    let case = if physical {
        "physical-work-areas".to_owned()
    } else {
        format!(
            "sim-{}x{}-{}to{}",
            width(from.work),
            height(from.work),
            from.dpi,
            to.dpi
        )
    };
    let mut desktop = Desktop::default();
    layout.reflow(items, true, &mut desktop)?;
    let mut canvas = Canvas::new(layout.bounds, Background::Transparent)?;
    let sizes = [from, to].map(|m| m.dpi.div_ceil(2) as i32);
    warm(images, items.len(), &sizes)?;
    canvas.draw(&desktop, images, true)?;
    let source = desktop.icon_frame(PHOTO);
    let start = center(source.icon);
    let dest = center(to.work);
    let before = ink(&mut canvas, &source);
    let mut tiles = vec![tile(&mut canvas, &source)];
    let source_ok = desktop
        .frames()
        .iter()
        .all(|f| geometry(&desktop, f, from) && ink(&mut canvas, f).visible(f));
    if retain_full {
        full(report, &mut canvas, &case, "before")?;
    }

    desktop.select_item(PHOTO);
    desktop.set_selected(LINK, true);
    desktop.down(start, Mods::default());
    desktop.move_to(dest);
    canvas.draw(&desktop, images, true)?;
    let ghosts: Vec<_> = desktop.frames().into_iter().filter(|f| f.ghost).collect();
    let mut ghost_ok =
        ghosts.len() == MOVED.len() && MOVED.iter().all(|id| ghosts.iter().any(|f| f.id == *id));
    for f in &ghosts {
        ghost_ok &= geometry(&desktop, f, to) && ink(&mut canvas, f).visible(f);
    }
    let preview = ghosts.iter().find(|f| f.id == PHOTO).map(|f| {
        tiles.push(tile(&mut canvas, f));
        ink(&mut canvas, f)
    });
    if retain_full {
        full(report, &mut canvas, &case, "drag")?;
    }
    desktop.up(dest);
    canvas.draw(&desktop, images, true)?;
    let landed = desktop.icon_frame(PHOTO);
    let after = ink(&mut canvas, &landed);
    // During motion the group is pointer-relative. Only the final raster
    // may differ by one common translation to the destination grid.
    let grip = ghosts.iter().find(|f| f.id == PHOTO).ok_or("缺少主拖影")?;
    let dx = landed.icon.left - grip.icon.left;
    let dy = landed.icon.top - grip.icon.top;
    let snapped = |r: Rect| Rect {
        left: r.left + dx,
        right: r.right + dx,
        top: r.top + dy,
        bottom: r.bottom + dy,
    };
    ghost_ok &=
        center(grip.icon).x.abs_diff(dest.x) <= 1 && center(grip.icon).y.abs_diff(dest.y) <= 1;
    let after_ok = desktop.selection().eq(MOVED)
        && desktop.frames().iter().all(|f| {
            let screen = if MOVED.contains(&f.id) { to } else { from };
            !f.ghost && geometry(&desktop, f, screen) && ink(&mut canvas, f).visible(f)
        })
        && ghosts.iter().all(|f| {
            let end = desktop.icon_frame(f.id);
            end.icon == snapped(f.icon)
                && end.bounds == snapped(f.bounds)
                && end.lines == f.lines
                && desktop.grid_centers().any(|c| {
                    c.x == end.icon.left + width(end.icon) / 2
                        && c.y == end.icon.top + height(end.icon) / 2
                })
        });
    tiles.push(tile(&mut canvas, &landed));
    let name = format!("{case}.png");
    report.save(&name, &row(&tiles))?;
    let crossed = if physical {
        physical_cross(start, center(landed.icon))
    } else {
        landed.icon.right <= 0
    };
    let ok = source_ok && ghost_ok && after_ok && crossed;
    if retain_full || !ok {
        full(report, &mut canvas, &case, "after")?;
    }
    report.check(&case,"two-item cross; exact DPI size, bounds, inside/outside hits and landing; ink span >=50%, ghost peak 148+/-2",
        format!("before={source_ok} ghost={ghost_ok} after={after_ok} crossed={crossed} px={sizes:?} start={:?} end={:?} photo={before:?}->{preview:?}->{after:?}",source.icon,landed.icon),
        &name,ok,"size_pixels_or_hit_mismatch");
    Ok(())
}

pub(super) fn inspect(
    report: &mut Report,
    items: &[Item],
    images: &mut Images,
    physical: Layout,
) -> AppResult<()> {
    for resolution in 0..DISPLAYS.len() {
        for scale in 0..DPI.len() {
            let layout = generated(resolution, scale);
            drag(
                report,
                items,
                images,
                &layout,
                false,
                resolution == 0 && scale == 0,
            )?;
        }
    }
    if physical.monitors.len() < 2 {
        report.check(
            "physical-work-areas",
            "two physical monitors",
            "single monitor".into(),
            "",
            false,
            input::NEEDS_SCREENS,
        );
    } else {
        drag(report, items, images, &physical, true, true)?;
    }
    Ok(())
}
