//! One drag handle, a comparison switch and close. Layout and hit tests
//! share the same physical coordinates at every DPI.
use super::*;
use crate::text::Font;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    Toggle,
    Close,
}

fn area(dpi: u32, left: i32, right: i32, inset: i32) -> Rect {
    let px = |dip| (dip * dpi as i32 + 48) / 96;
    Rect {
        left: px(left),
        right: px(right),
        top: px(inset),
        bottom: rail::height(dpi) - px(inset),
    }
}

fn win(r: Rect) -> RECT {
    theme::rect(r.left, r.top, r.right, r.bottom)
}

impl Button {
    fn bounds(self, dpi: u32) -> Rect {
        match self {
            Self::Toggle => area(dpi, 326, 422, 7),
            Self::Close => area(dpi, 428, 464, 6),
        }
    }
}

pub(super) fn button(p: Point, dpi: u32) -> Option<Button> {
    [Button::Toggle, Button::Close]
        .into_iter()
        .find(|b| b.bounds(dpi).contains(p))
}

pub(super) fn paint(dib: &mut Dib, font: &Font, dpi: u32, state: State, pressed: Option<Button>) {
    let high = state == State::Contrast;
    let a = theme::Palette::styled(Design::INITIAL, false, high);
    let px = |dip| (dip * dpi as i32 + 48) / 96;
    let bar = area(dpi, 88, 472, 0);
    let toggle = win(Button::Toggle.bounds(dpi));
    let close = win(Button::Close.bounds(dpi));
    let saved = unsafe { SaveDC(dib.dc) };
    unsafe {
        SetBkMode(dib.dc, TRANSPARENT);
    }
    let mut c = theme::Canvas {
        image: dib,
        dpi: dpi as i32,
        colors: a,
    };
    c.fill(win(bar), a.paper, 0);
    let (status, ink) = match state {
        State::Off => ("", a.muted),
        State::Waiting => ("等待壁纸", a.muted),
        State::Missing => ("暂无壁纸画面", a.ink),
        State::Connected => ("已连接", a.ink),
        State::Live => ("实时", a.accent),
        State::Contrast => ("高对比度", a.ink),
        State::Opaque => ("无玻璃面板", a.ink),
    };
    for x in [105, 111] {
        for y in [17, 23, 29] {
            c.fill(
                theme::rect(px(x), px(y), px(x + 3), px(y + 3)),
                a.muted,
                px(1),
            );
        }
    }
    c.text(
        win(area(dpi, 126, 198, 0)),
        "壁纸试镜",
        font,
        a.ink,
        DT_LEFT,
    );
    c.text(win(area(dpi, 206, 320, 0)), status, font, ink, DT_LEFT);
    if !high {
        let (label, fill, text) = if state == State::Off {
            ("开启模糊", a.blue, a.on_blue)
        } else {
            ("关闭模糊", a.active, a.ink)
        };
        let fill = if pressed == Some(Button::Toggle) {
            theme::mix(fill, text, 35)
        } else {
            fill
        };
        c.fill(toggle, fill, px(13));
        c.text(toggle, label, font, text, DT_CENTER);
    }
    if pressed == Some(Button::Close) {
        c.fill(close, a.active, px(12));
    }
    c.text(close, "✕", font, a.ink, DT_CENTER);
    unsafe {
        let _ = RestoreDC(dib.dc, saved);
    }
    let width = dib.w as usize;
    // GDI writes RGB. Restore premultiplied alpha only inside the bar.
    for (y, row) in dib
        .pixels()
        .chunks_exact_mut(width)
        .take(bar.bottom as usize)
        .enumerate()
    {
        let (l, r) = bar.span(px(18), y as i32);
        row[..l as usize].fill(0);
        row[r as usize..].fill(0);
        for pixel in &mut row[l as usize..r as usize] {
            *pixel |= 0xff000000;
        }
    }
}
