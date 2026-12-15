use super::*;

fn rect(left: i32, top: i32, w: i32, h: i32) -> Rect {
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

#[test]
fn opacity_and_coverage_have_different_denominators() {
    let p = 0x80402010;
    assert_eq!(fade(p, 0), 0);
    assert_eq!(fade(p, 255), p);
    assert_eq!(fade(p, 128), 0x40201008);
    assert_eq!(over(0x80402010, 0x80000080), 0xc0201088);
    assert_eq!(over(p, 0), p);
    assert_eq!(over(0, p), p);
    assert_eq!(mix(0, 0xffffffff, 128), 0x80808080);
    assert_eq!(mix(0, p, 256), p);
    for p in [0, 0x01010001, 0x80402010, 0xff0078d7, 0xffffffffu32] {
        for alpha in 0..=255 {
            let scaled = p
                .to_be_bytes()
                .map(|v| ((u32::from(v) * alpha + 127) / 255) as u8);
            assert_eq!(fade(p, alpha), u32::from_be_bytes(scaled));
        }
    }
}

#[test]
fn focus_stays_on_the_global_checkerboard_and_preserves_premultiplication() {
    let area = rect(-5, -4, 8, 6);
    let mut data = [0x80201008; 48];
    data[9] = 0xe0909090;
    for x in area.left..area.right {
        Paint::new(area, rect(x, -10, 1, 20), &mut data).focus(area);
    }
    for (i, p) in data.into_iter().enumerate() {
        let (x, y) = (i as i32 % 8 - 5, i as i32 / 8 - 4);
        let border = ((x == -4 || x == 1) && (-3..=0).contains(&y))
            || ((y == -3 || y == 0) && (-4..=1).contains(&x));
        let expected = if i == 9 {
            0xe06f6f6f
        } else if border && (x + y) % 2 != 0 {
            0xf7dfeff7
        } else {
            0x80201008
        };
        assert_eq!(p, expected, "{x}, {y}");
    }
}

#[test]
fn collapsed_marquees_keep_both_edges_for_damage_tracking() {
    let area = rect(-2, -2, 5, 5);
    let mut data = [0; 25];
    let mut out = Paint::new(area, area, &mut data);
    out.edge(rect(0, -2, 0, 5), 0xffffffff);
    out.edge(rect(-2, 0, 5, 0), 0xff123456);
    assert_eq!(&data[..5], &[0; 5]);
    assert_eq!(&data[5..15], &[0xff123456; 10]);
    assert_eq!(&data[15..20], &[0, 0xffffffff, 0xffffffff, 0, 0]);
    assert_eq!(&data[20..], &[0; 5]);
}

#[test]
fn icon_filters_keep_distinct_grids_and_transparent_gutters() {
    let p = 0x80402010;
    let src = [0, p];
    let image = ImageRef::new(2, 1, &src);
    let nearest = image.icon_bitmap(4);
    assert_eq!(nearest, [0, 0, 0, 0, 0, 0, p, p, 0, 0, p, p, 0, 0, 0, 0]);

    let area = rect(-7, -4, 7, 4);
    let mut smooth = [0; 28];
    for x in area.left..area.right {
        Paint::new(area, rect(x, -4, 1, 4), &mut smooth).smooth_icon(image, area, 255);
    }
    let row = [0, 0, 0x20100804, 0x6030180c, p, 0, 0];
    assert_eq!(&smooth[..7], &[0; 7]);
    assert_eq!(&smooth[7..14], &row);
    assert_eq!(&smooth[14..21], &row);
    assert_eq!(&smooth[21..], &[0; 7]);

    let src = [p; 5];
    let thin = ImageRef::new(5, 1, &src);
    assert_eq!(thin.icon_bitmap(2), [0; 4]);
    let mut data = [0; 4];
    let slot = rect(0, 0, 2, 2);
    Paint::new(slot, slot, &mut data).smooth_icon(thin, slot, 255);
    assert_eq!(data, [p, p, 0, 0]);
}

#[test]
fn projected_texels_round_each_axis_and_clamp_at_image_edges() {
    let src = ImageRef::new(2, 2, &[0xff000000, 0xffffff00, 0x80402010, 0]);
    assert_eq!(src.sample_linear(128, 128), 0xa0504804);
    assert_eq!(src.sample_linear(-128, i64::MAX), 0x80402010);
    assert_eq!(src.sample_linear(512, -128), 0xffffff00);
}

#[test]
fn nested_clips_match_fresh_single_row_targets_and_full_frame() {
    let area = rect(-11, -9, 17, 13);
    let backdrop: Vec<_> = (0..221)
        .map(|n| if n % 3 == 0 { 0 } else { 0xff352800 | n })
        .collect();
    let image = ImageRef::new(
        3,
        2,
        &[0, 0x80402010, 0xff123456, 0x40030201, 0, 0x01000101],
    );
    let paint = |mut out: Paint<'_>, background: &[u32]| {
        out.restore(area, background);
        out.fill(rect(-15, -11, 12, 13), 0x60203341);
        let slot = rect(-9, -8, 10, 9);
        if let Some(mut child) = out.clipped(slot) {
            child.image(image, -12, -10, 16, 11, 148);
            child.smooth_icon(image, rect(-11, -8, 15, 13), 107);
            child.dot(-10, -8, 0xffffffff);
        }
        out.edge(area, 0x50401008);
        out.focus(area);
    };
    let mut full = [0xffffffff; 221];
    paint(
        Paint::new(area, rect(-15, -17, 34, 28), &mut full),
        &backdrop,
    );
    let mut strips = [0xffffffff; 221];
    for y in area.top..area.bottom {
        let row = rect(area.left, y, 17, 1);
        paint(Paint::new(area, row, &mut strips), &backdrop);
        let i = (y - area.top) as usize * 17;
        let mut fresh = [0; 17];
        paint(Paint::new(row, area, &mut fresh), &backdrop[i..i + 17]);
        assert_eq!(fresh, full[i..i + 17]);
    }
    assert_eq!(strips, full);
}

#[test]
fn zero_extent_sources_destinations_and_empty_clips_paint_nothing() {
    let area = rect(-2, -1, 4, 3);
    let mut pixels = [0xff123456; 12];
    let mut out = Paint::new(area, area, &mut pixels);
    let empty = ImageRef::new(0, 1, &[]);
    let image = ImageRef::new(1, 1, &[0xffffffff]);
    assert_eq!(empty.sample_linear(0, 0), 0);
    assert!(image.icon_bitmap(0).is_empty());
    out.image(empty, -2, -1, 4, 3, 255);
    out.icon(empty, area, 255);
    out.smooth_icon(empty, area, 255);
    out.image(image, -1, 0, 0, 2, 255);
    out.image(image, -1, 0, 2, 0, 255);
    assert!(out.clipped(rect(-3, -2, 1, 1)).is_none());
    Paint::new(Rect::default(), area, &mut []).dot(0, 0, 0xffffffff);
    assert_eq!(pixels, [0xff123456; 12]);
}

#[test]
#[should_panic(expected = "invalid image length")]
fn mismatched_image_is_rejected_at_the_boundary() {
    ImageRef::new(2, 2, &[0; 3]);
}

#[test]
#[should_panic(expected = "invalid target length")]
fn padded_target_is_not_mistaken_for_a_tightly_packed_slice() {
    let area = rect(5, 6, 1, 2);
    Paint::new(area, area, &mut [0; 4]);
}
