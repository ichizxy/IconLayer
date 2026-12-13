use super::*;
use crate::input::{Grid, Limits};
use organizer::DesktopPlacementMode::{Free, Grid as Snapped};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Result<Self> {
        let root = std::env::temp_dir().join(format!(
            "desktop-arrivals-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&root)?;
        Ok(Self(root))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for name in ["before.txt", "between.txt", "after.txt"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn pending_receipts_share_only_the_current_directory_scan() -> Result<()> {
    let fixture = Fixture::new()?;
    let root = fixture.0.as_path();
    fs::write(root.join("before.txt"), [])?;
    let first = Directory::begin(root).unwrap();
    let between = root.join("between.txt");
    fs::write(&between, [])?;
    let second = Directory::begin(root).unwrap();
    let mut pass = DestinationScans::default();
    assert!(first.additions(pass.read(root)?).eq([between.clone()]));
    let after = root.join("after.txt");
    fs::write(&after, [])?;
    assert!(second.additions(pass.read(root)?).next().is_none());
    assert_eq!(pass.0.len(), 1);
    let mut next = DestinationScans::default();
    assert!(
        first
            .additions(next.read(root)?)
            .eq([after.clone(), between])
    );
    assert!(second.additions(next.read(root)?).eq([after]));
    assert_eq!(next.0.len(), 1);
    Ok(())
}

#[test]
fn last_settling_poll_matches_a_move_after_the_shared_scan() -> Result<()> {
    let fixture = Fixture::new()?;
    let from = fixture.0.join("before.txt");
    let to = fixture.0.join("after.txt");
    fs::write(&from, b"the same moved file")?;
    let mut transfer = Transfer {
        target: Directory::begin(&fixture.0).unwrap(),
        sources: vec![Source {
            key: Some(file_key(&from).expect("filesystem move witness")),
            fingerprint: fingerprint(&from),
            path: from.clone(),
        }],
    };
    let mut settling = SettleWindow::default();
    let start = Instant::now();
    assert!(matches!(
        settling.step(true, start),
        Some(Recheck::Shareable)
    ));
    assert!(matches!(
        settling.step(false, start),
        Some(Recheck::Independent)
    ));
    let mut same_tick = DestinationScans::default();
    assert!(
        same_tick
            .read(&fixture.0)?
            .contains(OsString::from("before.txt").as_os_str())
    );
    fs::rename(&from, &to)?;
    assert!(
        transfer
            .target
            .additions(same_tick.read(&fixture.0)?)
            .next()
            .is_none()
    );

    let deadline = start + Duration::from_secs(5);
    // Even a subsequent true InOperation observation cannot make a receipt
    // with a deadline use the stale peer snapshot.
    let recheck = settling.step(true, deadline).unwrap();
    assert_eq!(
        transfer.reconcile(DROPEFFECT_NONE, recheck, Some(&mut same_tick)),
        [to]
    );
    assert!(
        settling
            .step(false, deadline + Duration::from_nanos(1))
            .is_none()
    );
    Ok(())
}

fn point(x: i32, y: i32) -> Point {
    Point { x, y }
}

fn profile() -> Profile {
    Profile {
        dpi: 144,
        icon: 74,
        inset: point(20, 5),
        grid: Grid {
            bounds: Rect {
                left: 0,
                top: 0,
                right: 1932,
                bottom: 1311,
            },
            origin: point(10, 7),
            step: point(110, 118),
        },
        limits: Limits {
            double_ms: 500,
            double_width: 4,
            double_height: 4,
            drag_width: 4,
            drag_height: 4,
            single_click: false,
        },
        font: Default::default(),
        text_color: Default::default(),
        text_shadow: true,
        checkboxes: true,
    }
}

// Reference: the previous exhaustive slot search. Count eligibility checks,
// independently of rank comparisons and image/layout work outside the search.
fn exhaustive(
    p: &Profile,
    at: Anchor,
    occupied: &[Rect],
    furniture: &[Rect],
    checks: &mut usize,
) -> Option<Point> {
    let b = p.grid.bounds;
    if at.first && at.mode == Free {
        return Some(point(
            (at.point.x - p.icon / 2).clamp(b.left, b.right - p.icon) - p.inset.x,
            (at.point.y - p.icon / 2 - p.inset.y).clamp(b.top, b.bottom - p.icon - p.inset.y),
        ));
    }
    organization::grid_slots(p)
        .filter(|&cell| {
            *checks += 1;
            let icon = Visual::icon_rect(cell, p);
            !furniture.iter().any(|r| icon.intersection(*r).is_some())
                && if at.first {
                    !occupied.contains(&icon)
                } else {
                    icon.intersection(b) == Some(icon)
                        && occupied.iter().all(|r| icon.intersection(*r).is_none())
                }
        })
        .min_by_key(|c| {
            let dx = 2 * (i64::from(at.point.x) - i64::from(c.x)) + 1 - i64::from(p.grid.step.x);
            let dy = 2 * (i64::from(at.point.y) - i64::from(c.y)) + 1 - i64::from(p.grid.step.y);
            (dx * dx + dy * dy, c.y, c.x)
        })
}

#[test]
fn ranked_landing_matches_exhaustive_grid_and_checks_fewer_seats() {
    let p = profile();
    let slots: Vec<_> = organization::grid_slots(&p).collect();
    for stationary in [84, 168] {
        let mut occupied: Vec<_> = slots
            .iter()
            .take(stationary - 1)
            .map(|&cell| Visual::icon_rect(cell, &p))
            .collect();
        occupied.push(Visual::icon_rect(point(1630, 1017), &p));
        let furniture = vec![Rect {
            left: 1700,
            top: 252,
            right: 1932,
            bottom: 398,
        }];
        for (at, mode, first) in [
            (point(1640, 655), Snapped, true),
            (point(1640, 655), Snapped, false),
            (point(1116, 547), Snapped, true),
            (point(1795, 1174), Free, true),
        ] {
            let mut anchor = Anchor {
                monitor: [0; 4],
                point: at,
                mode,
                first,
            };
            let mut baseline_occupied = occupied.clone();
            let mut work_before = 0;
            let mut landing = Landing {
                profile: &p,
                at: anchor,
                occupied: occupied.clone(),
                furniture: furniture.clone(),
                slots: None,
            };
            for _ in 0..12 {
                let expected =
                    exhaustive(&p, anchor, &baseline_occupied, &furniture, &mut work_before);
                assert_eq!(landing.next(), expected);
                let Some(cell) = expected else { break };
                baseline_occupied.push(Visual::icon_rect(cell, &p));
                anchor.first = false;
            }
            let work_after = slots.len() - landing.slots.unwrap().len();
            eprintln!(
                "stationary={stationary} release=({}, {}) {mode:?}/first={first} grid_slots={} eligibility_checks={work_before}->{work_after}",
                at.x,
                at.y,
                slots.len()
            );
            assert!(work_after * 4 < work_before);
        }
    }

    let anchor = Anchor {
        monitor: [0; 4],
        point: point(0, 0),
        mode: Snapped,
        first: true,
    };
    let mut full = Landing {
        profile: &p,
        at: anchor,
        occupied: slots.iter().map(|&c| Visual::icon_rect(c, &p)).collect(),
        furniture: vec![],
        slots: None,
    };
    assert!(full.next().is_none());
}
