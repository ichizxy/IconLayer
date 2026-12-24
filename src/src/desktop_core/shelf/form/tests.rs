use super::*;
use crate::shelf::{Edge, Layout, Placement};

const HEADER_HEIGHT: i32 = 48;

#[test]
fn live_sample_keeps_every_native_control_and_focus_ring_clear() {
    for design in Design::ALL {
        for dpi in [96, 120, 144, 192] {
            for width in [390, 560, 672] {
                for height in (390..=710).step_by(5) {
                    let fit = Metrics::fit(
                        design,
                        dpi,
                        width * dpi / 96,
                        height * dpi / 96,
                        HEADER_HEIGHT,
                    );
                    let form = fit.project();
                    for page in PAGE..=LAST_PAGE {
                        let Some(sample) = form.sample(page) else {
                            assert!(height < 610, "{fit:?} {page}");
                            assert!(height < 450 || page < PAGE + 3, "{fit:?} {page}");
                            continue;
                        };
                        assert!(sample.bottom - sample.top >= fit.px(68) - 1);
                        assert!(sample.top >= fit.px(fit.tabs()));
                        assert!(sample.bottom < fit.px(fit.footer()));
                        for c in form.widgets().iter().filter(|c| c.visible(page)) {
                            assert!(!sample.overlaps(c.focus), "{fit:?} {sample:?} {c:?}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn identities_and_tab_order_are_independent_of_presentation() {
    // Public child IDs in the original native creation order, excluding
    // static labels. A new geometry must never change the keyboard order.
    let pages: [&[i32]; 5] = [
        &[
            20, 30, 31, 32, 33, 34, 35, 37, 38, 40, 41, 50, 51, 52, 53, 54, 60, 61, 62, 63,
        ],
        &[
            70, 71, 80, 81, 82, 290, 90, 101, 102, 103, 104, 105, 106, 100, 111, 112, 113, 114,
            115, 116, 110, 320, 120, 321, 121,
        ],
        &[
            130, 131, 132, 133, 340, 140, 341, 141, 342, 142, 145, 146, 147, 344, 144, 170, 171,
            172, 173, 174, 175,
        ],
        &[350, 150, 355, 155, 356, 156, 360, 160, 351, 151],
        &[357, 157, 358, 158, 359, 159, 152, 153, 354, 154],
    ];
    for design in Design::ALL {
        for (dpi, w, h) in [
            (96, 390, 390),
            (120, 699, 584),
            (96, 560, 468),
            (96, 599, 484),
            (96, 600, 483),
            (96, 600, 484),
            (144, 1800, 1100),
        ] {
            let m = Metrics::fit(design, dpi, w, h, HEADER_HEIGHT);
            let form = m.project();
            for (n, expected) in pages.iter().enumerate() {
                let page = PAGE + n as i32;
                let widgets: Vec<_> = form.widgets().iter().filter(|c| c.visible(page)).collect();
                let order: Vec<_> = widgets
                    .iter()
                    .filter(|c| !matches!(c.kind, Kind::Text { .. }))
                    .map(|c| c.id)
                    .collect();
                assert_eq!(
                    order,
                    [&[10, 11, 12, 13, 14], *expected, &[3, 4, 1, 2]].concat()
                );
                for (i, c) in widgets.iter().enumerate() {
                    assert_eq!(c.focus.intersection(c.area), Some(c.area), "{m:?} {c:?}");
                    assert!(c.focus.contains(c.area.middle()));
                    assert!(c.focus.left >= 0 && c.focus.top >= m.px(HEADER_HEIGHT));
                    assert!(c.focus.right <= w && c.focus.bottom <= h);
                    assert!(
                        widgets[i + 1..]
                            .iter()
                            .all(|other| !c.area.overlaps(other.area)),
                        "{m:?} {c:?}"
                    );
                    assert!(!c.label.is_empty());
                }
                assert!(form.dividers(page).count() > 0);
                assert_eq!(adjacent_page(adjacent_page(page, true), false), page);
            }
        }
    }
    assert_eq!(adjacent_page(PAGE, true), LAST_PAGE);
    assert_eq!(adjacent_page(LAST_PAGE, false), PAGE);
}

#[test]
fn labels_groups_sliders_and_swatches_resolve_to_the_same_parameter() {
    let form = Metrics::fit(Design::Night, 144, 1600, 960, HEADER_HEIGHT).project();
    let get = |id| form.widget(id).unwrap();
    let mut ids = std::collections::BTreeSet::new();
    for &c in form.widgets() {
        assert!(ids.insert(c.id), "{c:?}");
        if let Some(group) = c.kind.group() {
            assert!(group.contains(&c.id));
            for id in group.clone() {
                let sibling = get(id);
                assert_eq!(sibling.page, c.page);
                assert_eq!(sibling.kind.group().unwrap(), group);
            }
        }
        match c.kind {
            Kind::Text { target } => {
                let control = get(target);
                assert_eq!(c.id, target + LABEL);
                assert_eq!(c.page, control.page);
                assert!(matches!(
                    control.kind,
                    Kind::Shape | Kind::Radio { .. } | Kind::Edit(_) | Kind::Screen
                ));
            }
            Kind::Track { edit, field } => {
                let control = get(edit);
                assert_eq!(control.track(), Some((c.id, field)));
                assert_eq!((control.label, control.page), (c.label, c.page));
            }
            Kind::Color { edit, field, .. } => {
                let control = get(edit);
                assert_eq!(control.kind, Kind::Edit(Field::Color(field)));
                assert!(control.swatches().unwrap().contains(&c.id));
                assert_eq!(control.page, c.page);
            }
            _ => {}
        }
    }
    assert_eq!(get(ALPHA).page, APPEARANCE);
    assert_eq!(
        get(ALPHA).track(),
        Some((ALPHA_TRACK, NumberField::Transparency))
    );
    assert_eq!(get(WIDTH).track(), None);
    assert_eq!(get(SAVE).kind, Kind::Save);
    assert_eq!(get(CANCEL).kind, Kind::Cancel);
    assert_eq!(get(RESET).kind, Kind::Reset);
    assert_eq!(get(QUICK).kind, Kind::Quick);
}

#[test]
fn projected_choices_and_edits_change_only_valid_draft_values() -> AppResult<()> {
    let design = Design::Day;
    let form = Metrics::fit(design, 96, 880, 740, HEADER_HEIGHT).project();
    let get = |id| form.widget(id).unwrap();
    let mut w = Workspace::default();
    let id = w.create(
        Layout::Grid,
        "常用",
        Placement {
            screen: "first".into(),
            x: -20,
            y: 30,
            width: 510,
            height: 320,
        },
    )?;
    assert!(!get(EDGE).enabled(w.panel(id).unwrap(), 2));
    get(MODE + 2).press(&mut w, id, design)?;
    get(EDGE + 3).press(&mut w, id, design)?;
    let p = w.panel(id).unwrap();
    assert_eq!((p.style.layout, p.style.edge), (Layout::Dock, Edge::Left));
    assert!(get(EDGE + 3).checked(PAGE, p));
    assert!(!get(X).enabled(p, 2) && get(Y).enabled(p, 2));
    assert!(!get(SCREEN).enabled(p, 1) && get(SCREEN).enabled(p, 2));
    get(LOCK).press(&mut w, id, design)?;
    assert!(!get(SCREEN).enabled(w.panel(id).unwrap(), 2));
    let original = w.clone();
    for (key, text) in [(NAME, ""), (TINT, "#012"), (ALPHA, "101"), (WIDTH, "400")] {
        assert!(get(key).input(&mut w, id, text).is_err());
        assert_eq!(w, original);
    }
    get(TINT).input(&mut w, id, "#12ef34")?;
    assert_eq!(get(TINT).text(w.panel(id).unwrap()), "#12EF34");
    get(RESET).press(&mut w, id, design)?;
    let style = w.panel(id).unwrap().style;
    assert_eq!(style.edge, Edge::Left);
    assert_eq!(
        Some((style.tint, style.accent)),
        design.initial_panel_colors()
    );
    Ok(())
}
