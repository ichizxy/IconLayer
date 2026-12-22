use super::*;
use crate::settings::private_session;
use windows::core::w;

#[test]
fn action_ink_and_selection_contrast() {
    fn luminance(color: u32) -> f64 {
        let linear = |shift: u32| {
            let v = f64::from((color >> shift) & 255) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
    }
    for design in Design::ALL {
        for dark in [false, true] {
            let a = Palette::styled(design, dark, false);
            for (ink, paper) in [
                (a.on_blue, a.blue),
                (a.accent, a.active),
                (a.muted, a.paper),
                (a.ink, a.soft),
            ] {
                let (l, r) = (luminance(ink), luminance(paper));
                assert!(
                    (l.max(r) + 0.05) / (l.min(r) + 0.05) >= 4.5,
                    "{design:?} {dark}"
                );
            }
        }
    }
}

#[test]
fn one_vertical_indicator_across_children_and_reversals() -> AppResult<()> {
    private_session(|hwnd| {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let motion = Controls::new(hwnd, false);
        motion.test_clock(true, true);
        let first = rect(28, 12, 136, 54);
        let next = rect(28, 54, 136, 96);
        for design in Design::ALL {
            motion.set_design(design);
            motion.select_side(10..=11, first, true);
            assert_eq!(motion.side_indicator(10, first).center, 21.);
            motion.select_side(10..=11, next, true);
            motion.test_elapsed(40);
            let mark = motion.side_indicator(10, first);
            assert!(mark.center > 21. && mark.center < 63.);
            assert_eq!(mark.center - 42., motion.side_indicator(11, next).center);
            let now = std::time::Instant::now();
            let mut reference = design.definition().control_motion.center.spring(33.);
            reference.retarget(75., now, true);
            reference.tick(now + std::time::Duration::from_millis(40));
            assert_eq!(mark.center, reference.value() - 12.);
            motion.select_side(10..=11, first, true);
            assert_eq!(motion.side_indicator(10, first).velocity, mark.velocity);
            assert_eq!(motion.side_indicator(10, first).center, mark.center);
            motion.test_elapsed(600);
            assert!(!motion.running());
            assert_eq!(motion.side_indicator(10, first).center, 21.);
        }
        motion.preferences(true);
        motion.select_side(10..=11, next, true);
        assert_eq!(motion.side_indicator(11, next).center, 21.);
        assert!(!motion.running());
        let a = Palette::styled(Design::Native, false, true);
        assert_eq!(a.on_blue, system(COLOR_HIGHLIGHTTEXT));
        assert_eq!(a.blue, system(COLOR_HIGHLIGHT));
        motion.stop();
        Ok(())
    })
}

const REST: State = State {
    enabled: true,
    checked: false,
    hot: false,
    pressed: false,
    focused: false,
    heat: 0.,
    press: 0.,
    rate: 0.,
};

/// Optional contact sheet uses exactly the shared DIB/child paint paths.
/// Render both sides of each boundary at a fractional DPI as well.
#[test]
fn control_faces_and_continuous_index() -> AppResult<()> {
    private_session(|_| {
        for dpi in [96, 120, 144, 192] {
            let px = |n| (n * dpi + 48) / 96;
            let icons = font(px(16), 400, w!("Segoe MDL2 Assets"))?;
            let mut sheet = Dib::new(px(288 * Design::ALL.len() as i32), px(536))?;
            let buffer = Buffer::default();
            for (column, design) in Design::ALL.into_iter().enumerate() {
                let typography = design.definition().typography;
                let family = windows::core::HSTRING::from(typography.family);
                let body = font(px(typography.body), 400, PCWSTR(family.as_ptr()))?;
                for dark in [false, true] {
                    let a = Palette::styled(design, dark, false);
                    let ox = px(column as i32 * 288);
                    let oy = if dark { px(268) } else { 0 };
                    let area =
                        |x, y, w, h| rect(ox + px(x), oy + px(y), ox + px(x + w), oy + px(y + h));
                    let mut c = Canvas {
                        image: &mut sheet,
                        dpi,
                        colors: a,
                    };
                    c.fill(area(0, 0, 288, 268), a.paper, 0);
                    let button = |r: RECT, state: State, kind, text: &str| {
                        let face = rect(0, 0, r.right - r.left, r.bottom - r.top);
                        buffer.paint(sheet.dc, r, |image| {
                            let mut c = Canvas {
                                image,
                                dpi,
                                colors: a,
                            };
                            c.fill(face, a.paper, 0);
                            c.button(face, state, kind, text, &body, &icons);
                            if state.focused {
                                c.focus(face, matches!(kind, Button::Primary));
                            }
                        })
                    };
                    let active = State {
                        checked: true,
                        ..REST
                    };
                    let down = State {
                        heat: 1.,
                        press: 1.,
                        hot: true,
                        pressed: true,
                        ..REST
                    };
                    let mark = |i: i32, n, width, chosen: f64| Indicator {
                        center: f64::from(px(width)) * (chosen - f64::from(i)),
                        width: f64::from(px(width)),
                        velocity: 0.,
                        first: i == 0,
                        last: i == n - 1,
                    };
                    for (i, (glyph, label)) in [("\u{e790}", "外观"), ("\u{e8fd}", "右键菜单")]
                        .into_iter()
                        .enumerate()
                    {
                        let i = i as i32;
                        let b = Button::Tab(glyph, mark(i, 2, 128, 0.5));
                        button(
                            area(16 + i * 128, 6, 128, 44),
                            if i == 0 { active } else { REST },
                            b,
                            label,
                        )?;
                    }
                    let options = &Design::ALL[..Design::ALL.len().min(4)];
                    for (i, label) in options.iter().enumerate() {
                        let i = i as i32;
                        let b = Button::Option(mark(i, options.len() as i32, 64, 1.5));
                        button(
                            area(16 + i * 64, 60, 64, 32),
                            if i == 1 { active } else { REST },
                            b,
                            label.label(),
                        )?;
                    }
                    for i in 0..2 {
                        let b = Button::Switch(Spring::new(f64::from(i), 125, 0.75));
                        button(
                            area(16 + i * 128, 102, 128, 30),
                            if i == 1 { active } else { REST },
                            b,
                            "图标",
                        )?;
                    }
                    let r = area(16, 138, 256, 28);
                    buffer.paint(sheet.dc, r, |image| {
                        let mut c = Canvas {
                            image,
                            dpi,
                            colors: a,
                        };
                        let bounds = rect(0, 0, px(256), px(28));
                        c.fill(bounds, a.paper, 0);
                        let x = f64::from(px(158));
                        c.rail(bounds, rect(px(8), 0, px(248), 0), REST, x, x);
                    })?;
                    button(area(16, 174, 80, 34), REST, Button::Primary, "确定")?;
                    button(area(104, 174, 80, 34), down, Button::Primary, "确定")?;
                    let focused = State {
                        focused: true,
                        ..REST
                    };
                    button(area(192, 174, 80, 34), focused, Button::Secondary, "取消")?;
                    let off = State {
                        enabled: false,
                        ..REST
                    };
                    button(
                        area(16, 220, 114, 34),
                        off,
                        Button::Switch(Spring::new(0., 125, 0.75)),
                        "锁定",
                    )?;
                    for i in 0..2 {
                        let b = Button::SideTab("", mark(i, 2, 24, 1.));
                        button(
                            area(154, 214 + i * 24, 116, 24),
                            REST,
                            b,
                            if i == 0 { "外观" } else { "右键菜单" },
                        )?;
                    }
                    let width = sheet.w;
                    let pixels = sheet.pixels();
                    let at = |x, y| pixels[((oy + px(y)) * width + ox + px(x)) as usize] & 0xffffff;
                    assert_eq!(at(155, 237), a.accent);
                    assert_eq!(at(155, 238), a.accent);
                    assert_eq!(at(31, 191), a.blue);
                    assert_ne!(at(119, 191), a.blue);
                }
            }
            if let Some(dir) = std::env::var_os("ICON_LAYER_SETTINGS_CAPTURE") {
                let path = std::path::Path::new(&dir).join(format!("design-{dpi}.png"));
                sheet
                    .image()
                    .write(std::fs::File::create_new(path).map_err(|e| e.to_string())?)?;
            }
        }
        Ok(())
    })
}
