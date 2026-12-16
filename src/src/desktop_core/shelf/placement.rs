//! A conservative first frame: reserve the actual imported cells, then try
//! the primary display first. Empty saved workspaces bypass this entirely.
use super::{Edge, Layout, Panel, Placement, Workspace};
use crate::{
    AppResult,
    model::{Desktop, Point, Rect, board::Board},
    screens::Monitor,
};
use ui_core::Design;

// Enough for twelve default icons along either axis. These are limits, not
// the initial on-screen dimensions; the board projects the actual content.
pub(super) const DOCK_LIMITS: (i32, i32) = (720, 112);

fn dip(px: i32, m: &Monitor) -> i32 {
    (px as f64 * 96. / m.dpi.max(1) as f64).round() as i32
}

fn size(m: &Monitor) -> (i32, i32) {
    (
        dip(m.work.right - m.work.left, m),
        dip(m.work.bottom - m.work.top, m),
    )
}

pub fn at(m: &Monitor, p: Point, kind: Layout) -> Placement {
    let dock = kind == Layout::Dock;
    let (width, height) = if dock { DOCK_LIMITS } else { (358, 260) };
    let (w, h) = size(m);
    Placement {
        screen: m.id.clone(),
        x: (dip(p.x - m.work.left, m) - if dock { width / 2 } else { 24 })
            .clamp(0, (w - width).max(0)),
        y: (dip(p.y - m.work.top, m) - 16).clamp(0, (h - height).max(0)),
        width,
        height,
    }
}

impl Workspace {
    pub(super) fn create_at(
        &mut self,
        layout: Layout,
        m: &Monitor,
        p: Point,
        design: Design,
        total: usize,
    ) -> AppResult<&mut Panel> {
        let dock = layout == Layout::Dock;
        let free = dock
            && self.panels.iter().any(|other| {
                other.placement.screen == m.id
                    && other.style.layout == Layout::Dock
                    && other.style.edge == Edge::Bottom
            });
        let title = if dock { "Dock" } else { "收纳盒" };
        let id = self.create(layout, title, at(m, p, layout))?;
        let new = self.panel_mut(id).expect("new panel");
        new.style.reset(design);
        if free {
            new.style.edge = Edge::Free;
        }
        if dock {
            let bounds = Board::initial_bounds(new, m, total);
            let width = bounds.right - bounds.left;
            let x = (p.x - m.work.left - width / 2).clamp(0, m.work.right - m.work.left - width);
            new.placement.x = dip(x, m);
        }
        Ok(new)
    }
}

pub(super) fn detached(source: &Panel) -> Placement {
    let mut place = source.placement.clone();
    const OFFSET: i32 = 40;
    const GAP: i32 = 12;
    place.x += if place.x > place.width {
        -place.width - GAP
    } else {
        OFFSET
    };
    place.y += if place.y > OFFSET + 8 {
        -OFFSET
    } else {
        OFFSET
    };
    place
}

// Search in rows from the requested corner/edge. Use the actual projection
// to determine the collapsed size, rather than duplicating chrome metrics.
fn vacant(panel: &Panel, frame: Rect, m: &Monitor, occupied: &[Rect]) -> Option<Placement> {
    let work = m.work;
    let width = frame.right - frame.left;
    let height = frame.bottom - frame.top;
    let pad = (8 * m.dpi as i32 / 96).max(2);
    let right = work.right - width - pad;
    let bottom = work.bottom - height - pad;
    if right < work.left + pad || bottom < work.top + pad {
        return None;
    }
    let dock = panel.style.layout == Layout::Dock;
    let x = if dock {
        (work.left + work.right - width) / 2
    } else {
        right - pad
    };
    let y = if dock { frame.top } else { work.top + 2 * pad };
    let mut rows = vec![y.clamp(work.top + pad, bottom)];
    for r in occupied {
        // Candidate rows immediately above/below the nearest obstruction.
        rows.push(if dock {
            r.top - height - pad
        } else {
            r.bottom + pad
        });
    }
    rows.retain(|top| *top >= work.top + pad && *top <= bottom);
    rows.sort_unstable_by_key(|top| top.abs_diff(y));
    rows.dedup();
    for top in rows {
        let mut blocks = occupied
            .iter()
            .filter(|r| r.top < top + height + pad && r.bottom > top - pad)
            .map(|r| (r.left - pad - width, r.right + pad))
            .collect::<Vec<_>>();
        blocks.sort_unstable();
        let mut start = work.left + pad;
        let mut best: Option<i32> = None;
        for (limit, end) in blocks.into_iter().chain([(right, right)]) {
            if start <= limit.min(right) {
                let left = x.clamp(start, limit.min(right));
                if best.is_none_or(|prev| left.abs_diff(x) < prev.abs_diff(x)) {
                    best = Some(left);
                }
            }
            start = start.max(end);
            if start > right {
                break;
            }
        }
        if let Some(left) = best {
            return Some(Placement {
                x: dip(left - work.left, m),
                y: dip(top - work.top, m),
                ..panel.placement.clone()
            });
        }
    }
    None
}

pub fn first_run(desktop: &Desktop, monitors: &[Monitor]) -> AppResult<Workspace> {
    let occupied = (0..desktop.layout_items().len())
        .map(|id| desktop.icon_frame(id).bounds)
        .collect::<Vec<_>>();
    seed(occupied, monitors, desktop.board.design())
}

fn seed(mut occupied: Vec<Rect>, monitors: &[Monitor], design: Design) -> AppResult<Workspace> {
    let mut ws = Workspace::default();
    for shape in [Layout::Grid, Layout::Dock] {
        for m in monitors {
            let (width, height) = size(m);
            if width < 240 || height < 128 {
                continue;
            }
            let mut trial = ws.clone();
            let new = trial.create_at(shape, m, Point::default(), design, 0)?;
            new.collapsed = shape != Layout::Dock;
            let id = new.id;
            let probe = Board::new(trial.clone(), &[], monitors, false);
            let frame = probe.frames().last().unwrap().bounds;
            let panel = trial.panel_mut(id).unwrap();
            let Some(place) = vacant(panel, frame, m, &occupied) else {
                continue;
            };
            if shape == Layout::Dock && place.y != dip(frame.top - m.work.top, m) {
                panel.style.edge = Edge::Free;
            }
            panel.placement = place;
            let result = Board::new(trial.clone(), &[], monitors, false);
            let bounds = result.frames().last().unwrap().bounds;
            if occupied.iter().any(|r| {
                r.left < bounds.right
                    && r.right > bounds.left
                    && r.top < bounds.bottom
                    && r.bottom > bounds.top
            }) {
                continue;
            }
            ws = trial;
            occupied.push(bounds);
            break;
        }
    }
    Ok(ws)
}

#[test]
fn defer_to_icons_and_work_areas() -> AppResult<()> {
    let primary = Rect {
        left: 0,
        top: 36,
        right: 1280,
        bottom: 720,
    };
    let other = Rect {
        left: -1920,
        top: -160,
        right: 0,
        bottom: 940,
    };
    let monitors = [
        Monitor {
            id: "primary".into(),
            work: primary,
            dpi: 96,
        },
        Monitor {
            id: "other".into(),
            work: other,
            dpi: 144,
        },
    ];
    assert!(
        seed(vec![primary, other], &monitors, Design::default())?
            .panels
            .is_empty()
    );
    let corner = Rect {
        left: -360,
        top: -160,
        right: 0,
        bottom: 4,
    };
    let center = Rect {
        left: -1200,
        top: 680,
        right: -720,
        bottom: 940,
    };
    let ws = seed(vec![primary, corner, center], &monitors, Design::default())?;
    let board = Board::new(ws, &[], &monitors, false);
    assert_eq!(board.frames().len(), 2);
    for frame in board.frames() {
        let r = frame.bounds;
        assert!(
            r.left >= other.left
                && r.right <= other.right
                && r.top >= other.top
                && r.bottom <= other.bottom
        );
        assert!(r.right <= corner.left || r.top >= corner.bottom);
        assert!(r.right <= center.left || r.left >= center.right || r.bottom <= center.top);
    }
    Ok(())
}
