use super::*;
use crate::shelf::edit::{Choice, ColorField, NumberField, RECIPES};
use ui_core::Design;

#[test]
fn reset_uses_the_registered_outer_radius_only_when_present() {
    for design in Design::ALL {
        for layout in [Layout::Grid, Layout::List, Layout::Dock] {
            let mut style = Style::new(layout);
            let standard = style.radius;
            style.radius = 13;
            style.reset(design);
            assert_eq!(
                style.radius,
                design.definition().panel_radius.unwrap_or(standard)
            );
            assert!(style.valid());
        }
    }
}

#[test]
fn numeric_edits_and_storage_agree_at_both_limits() -> AppResult<()> {
    use NumberField::*;
    // Freeze both the stored member and its legal interval independently of
    // the editor's own get/set pair, including inactive preferences.
    type Member = fn(&mut Panel) -> &mut i32;
    let cases: &[(NumberField, i32, i32, Member)] = &[
        (Width, 1, 65_535, |p| &mut p.placement.width),
        (Height, 1, 65_535, |p| &mut p.placement.height),
        (X, -1_000_000, 1_000_000, |p| &mut p.placement.x),
        (Y, -1_000_000, 1_000_000, |p| &mut p.placement.y),
        (Transparency, 0, 100, |p| &mut p.style.transparency),
        (Radius, 0, 128, |p| &mut p.style.radius),
        (Border, 0, 12, |p| &mut p.style.border),
        (HeaderHeight, 20, 128, |p| &mut p.style.header_height),
        (IconSize, 16, 192, |p| &mut p.style.icon_size),
        (Gap, 0, 128, |p| &mut p.style.gap),
        (FontSize, 8, 48, |p| &mut p.style.font_size),
        (Zoom, 0, 200, |p| &mut p.style.zoom),
        (DurationMs, 0, 3000, |p| &mut p.style.duration_ms),
        (DelayMs, 0, 60_000, |p| &mut p.style.delay_ms),
        (LensRadius, 0, 400, |p| &mut p.style.lens_radius),
        (LensLift, -1, 120, |p| &mut p.style.lens_lift),
        (WheelDistance, 1, 400, |p| &mut p.style.wheel_distance),
        (ScrollMs, -1, 2000, |p| &mut p.style.scroll_ms),
        (EdgeSpeed, 0, 40, |p| &mut p.style.edge_speed),
        (HoverMs, -1, 2000, |p| &mut p.style.hover_ms),
    ];
    let (mut ws, id, _) = start();
    for &(field, lo, hi, member) in cases {
        assert_eq!(field.limits(), (lo, hi));
        for value in [lo, hi] {
            let mut expected = ws.clone();
            *member(expected.panel_mut(id).unwrap()) = value;
            field.set(&mut ws, id, value)?;
            assert_eq!(field.get(ws.panel(id).unwrap()), value);
            assert_eq!(codec::decode(&codec::encode(&ws)?)?, expected);
        }
        for value in [lo - 1, hi + 1, i32::MIN, i32::MAX] {
            let mut invalid = ws.clone();
            assert!(field.set(&mut ws, id, value).is_err());
            assert_eq!(ws, invalid);
            *member(invalid.panel_mut(id).unwrap()) = value;
            assert!(codec::encode(&invalid).is_err(), "{field:?}: {value}");
        }
    }
    Ok(())
}

#[test]
fn incomplete_colors_do_not_reach_the_draft() -> AppResult<()> {
    let (mut ws, id, _) = start();
    for field in [ColorField::Tint, ColorField::Accent] {
        let style = &mut ws.panel_mut(id).unwrap().style;
        field.input(style, " #0aFeD1 ")?;
        assert_eq!(field.get(*style), 0x0afed1);
        let old = *style;
        for text in ["", "#", "#123", "abcde", "xxff00", "+12345", "#1234567"] {
            assert!(field.input(style, text).is_err());
            assert_eq!(*style, old);
        }
        field.input(style, "FFFFFF")?;
        assert_eq!(field.get(*style), 0xffffff);
        assert!(codec::encode(&ws).is_ok());
        let mut bad = ws.clone();
        let style = &mut bad.panel_mut(id).unwrap().style;
        match field {
            ColorField::Tint => style.tint = 0x1000000,
            ColorField::Accent => style.accent = 0x1000000,
        }
        assert!(codec::encode(&bad).is_err());
    }
    Ok(())
}

#[test]
fn choices_respect_locks_orientation_and_alternate_presentation() -> AppResult<()> {
    let (mut ws, id, _) = start();
    let grid = ws.panel(id).unwrap().style;
    let dock = Choice::Layout(Layout::Dock);
    let side = Choice::Edge(Edge::Left);
    let lock = Choice::Lock;
    lock.apply(&mut ws, id)?;
    let before = ws.clone();
    assert!(!dock.enabled(ws.panel(id).unwrap()));
    assert!(dock.apply(&mut ws, id).is_err());
    assert!(NumberField::X.set(&mut ws, id, 1).is_err());
    assert_eq!(ws, before);
    lock.apply(&mut ws, id)?;
    assert!(side.apply(&mut ws, id).is_err());
    dock.apply(&mut ws, id)?;
    let wide = ws.panel(id).unwrap().placement.clone();
    for edge in [Edge::Left, Edge::Right] {
        Choice::Edge(edge).apply(&mut ws, id)?;
        let p = ws.panel(id).unwrap();
        assert_eq!(
            (p.placement.width, p.placement.height),
            (wide.height, wide.width)
        );
        assert!(!NumberField::X.enabled(p));
        assert!(NumberField::Y.enabled(p));
    }
    let p = ws.panel_mut(id).unwrap();
    for recipe in &RECIPES {
        p.style = recipe.apply(p.style);
        assert!(p.style.valid() && recipe.selected(p.style));
        p.style.transparency = 73;
        assert!(recipe.selected(p.style));
        assert_eq!(p.style.edge, Edge::Right);
    }
    p.style.reset(Design::Day);
    assert_eq!(
        (p.style.tint, p.style.accent),
        Design::Day.initial_panel_colors().unwrap()
    );
    assert_eq!(p.style.edge, Edge::Right);
    assert_eq!(p.placement.height, wide.width);
    let reset = p.style;
    Choice::Layout(Layout::Grid).apply(&mut ws, id)?;
    assert_eq!(ws.panel(id).unwrap().style, grid);
    dock.apply(&mut ws, id)?;
    assert_eq!(ws.panel(id).unwrap().style, reset);
    Choice::Edge(Edge::Free).apply(&mut ws, id)?;
    assert_eq!(ws.panel(id).unwrap().placement, wide);
    Ok(())
}
