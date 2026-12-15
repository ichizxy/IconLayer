use super::*;
use crate::Point;

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

#[test]
fn clipping_and_bulk_coalescing_never_lose_visible_damage() {
    let bounds = rect(-80, -10, 20, 10);
    let mut damage = Damage::new(bounds);
    damage.include(rect(20, 0, 28, 5));
    damage.include(rect(-3, -5, -3, 7));
    assert!(damage.areas.is_empty());
    damage.include(rect(-82, -12, -79, -9));
    damage.include(rect(-79, -10, -78, -9));
    assert_eq!(damage.areas, [rect(-80, -10, -78, -9)]);
    let mut expected = damage.areas.clone();
    for x in (-76..24).step_by(2) {
        let r = rect(x, -1, x + 1, 3);
        if let Some(clip) = r.intersection(bounds) {
            expected.push(clip);
        }
        damage.include(r);
        assert!(damage.areas.len() <= 16);
        assert!(
            damage
                .areas
                .iter()
                .all(|&r| r.intersection(bounds) == Some(r))
        );
        for &clip in &expected {
            assert!(
                damage
                    .areas
                    .iter()
                    .any(|r| r.intersection(clip) == Some(clip))
            );
        }
    }
}

#[test]
fn moving_bands_cover_every_changed_pixel_even_when_collapsed() {
    // Model the actual one-pixel strokes, including both sides of a line.
    let pixel = |r: Rect, p: Point| {
        let Point { x, y } = p;
        if (r.left..r.right).contains(&x) && (y == r.top || y == r.bottom - 1)
            || (r.top + 1..r.bottom - 1).contains(&y) && (x == r.left || x == r.right - 1)
        {
            2
        } else {
            u8::from(r.contains(p))
        }
    };
    let area = rect(-2, -2, 2, 2);
    let band = |rect| {
        Some(Band {
            rect,
            fill: 1,
            edge: 2,
        })
    };
    let mut cases = Vec::new();
    for x in -3..=2 {
        for y in -3..=2 {
            for w in [0, 1, 4] {
                for h in [0, 1, 4] {
                    cases.push(rect(x, y, x + w, y + h));
                }
            }
        }
    }
    for &a in &cases {
        for &b in &cases {
            let mut damage = Damage::new(area);
            damage.band(band(a), band(b));
            for x in area.left..area.right {
                for y in area.top..area.bottom {
                    let p = Point { x, y };
                    if pixel(a, p) != pixel(b, p) {
                        assert!(
                            damage.areas.iter().any(|r| r.contains(p)),
                            "{a:?} {b:?} {p:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn stable_band_interior_is_retained_unless_style_changes() {
    let bounds = rect(-200, -100, 90, 80);
    let band = Band {
        rect: rect(-150, -100, 20, 55),
        fill: 1,
        edge: 2,
    };
    let mut damage = Damage::new(bounds);
    damage.band(Some(band), Some(band));
    assert!(damage.areas.is_empty());
    damage.band(
        Some(band),
        Some(Band {
            rect: Rect {
                right: 22,
                ..band.rect
            },
            ..band
        }),
    );
    assert_eq!(damage.areas, [rect(19, -100, 23, 55)]);
    for next in [
        None,
        Some(Band { fill: 3, ..band }),
        Some(Band { edge: 4, ..band }),
    ] {
        let mut damage = Damage::new(bounds);
        damage.band(Some(band), next);
        assert_eq!(damage.areas, [rect(-151, -100, 21, 56)]);
    }
}

#[test]
fn dense_nearby_or_excessive_patches_stay_together() {
    let a = rect(-512, -512, -256, 512);
    let b = rect(256, -512, 512, 512);
    // Exactly one megapixel, half covered; one more painted column is dense.
    assert!(Sparse::separated(&[a, b]).is_some());
    assert!(Sparse::separated(&[a, Rect { left: 255, ..b }]).is_none());
    let small = [a, b].map(|r| Rect { bottom: 511, ..r });
    assert!(Sparse::separated(&small).is_none());
    let many = [0, 1, 2, 3, 4].map(|i| rect(-1024 + i * 80, -512, -1008 + i * 80, 512));
    let far = Rect {
        left: 1020,
        right: 1024,
        ..b
    };
    let [left, right, third, fourth, ..] = many;
    assert!(Sparse::separated(&[left, right, third, fourth, far]).is_none());
    assert!(Sparse::separated(&[left, right, third, far]).is_some());
    let near = Rect {
        left: right.left - 1,
        ..right
    };
    assert!(Sparse::separated(&[left, far, near]).is_none());
}

#[test]
fn only_one_isolated_photo_change_can_split_an_upload() {
    let bounds = rect(-1800, -410, 700, 500);
    let left = rect(-1700, -380, -1400, 90);
    let right = rect(300, -100, 600, 470);
    let dirty = Some(left.enclosing(right));
    let photo = |pane| Some(GlassChange::Photo(pane));
    let panes = || {
        let mut damage = Damage::new(bounds);
        damage.glass(left, photo);
        damage.glass(right, photo);
        damage
    };
    let (clips, sparse) = panes().finish(None);
    assert_eq!(clips, [left, right]);
    assert_eq!(upload(bounds, &dirty, sparse.as_ref()), clips);
    assert!(upload(bounds, &Some(bounds), sparse.as_ref()).is_empty());
    assert!(upload(bounds, &None, None).is_empty());
    assert!(panes().finish(Some(left)).1.is_none());
    assert_eq!(upload(bounds, &dirty, None), dirty.as_slice());
    let mut foreground = Damage::new(bounds);
    foreground.include(left);
    foreground.glass(left, |_| panic!("already covered"));
    foreground.glass(right, photo);
    assert!(foreground.finish(None).1.is_none());
    let mut source = Damage::new(bounds);
    for pane in [left, right] {
        source.glass(pane, |_| Some(GlassChange::Source));
    }
    let (clips, sparse) = source.finish(None);
    assert_eq!(clips, [left, right]);
    assert!(sparse.is_none());
}
