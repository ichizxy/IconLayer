//! Desktop::ListView and Explorer::ListView have different selection parts.
//! Extract the desktop's premultiplied brushes and checkbox art once per DPI;
//! never sample the wallpaper or open an Explorer window.
use super::{Dib, Frame, Image, Paint, Rect};
use windows::{
    Win32::{
        Foundation::RECT,
        UI::{Controls::*, HiDpi::OpenThemeDataForDpi},
    },
    core::{PCWSTR, w},
};

struct Part {
    theme: HTHEME,
    id: i32,
}

impl Part {
    fn open(dpi: u32, class: PCWSTR, id: i32) -> Self {
        Self {
            theme: unsafe { OpenThemeDataForDpi(None, class, dpi) },
            id,
        }
    }

    fn image(&self, state: i32, side: Option<i32>) -> Option<Image> {
        if self.theme.is_invalid() {
            return None;
        }
        // UxTheme centres checkbox assets without scaling at intermediate
        // DPIs. Get the actual art first, fit it to the model's hit box later.
        let side = match side {
            Some(n) => n,
            None => {
                unsafe { GetThemePartSize(self.theme, None, self.id, state, None, TS_TRUE) }
                    .ok()?
                    .cx
            }
        };
        let mut dib = Dib::new(side, side).ok()?;
        dib.pixels().fill(0);
        let area = RECT {
            right: side,
            bottom: side,
            ..Default::default()
        };
        unsafe { DrawThemeBackground(self.theme, dib.dc, self.id, state, &area, None) }.ok()?;
        // Classic GDI themes can return RGB with no alpha. Such a DIB cannot
        // be passed to a layered window as an alpha mask.
        let image = dib.image();
        if image.data.iter().all(|p| *p == 0)
            || image.data.iter().any(|p| {
                let [a, r, g, b] = p.to_be_bytes();
                r.max(g).max(b) > a
            })
        {
            return None;
        }
        Some(image)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.theme.is_invalid() {
            unsafe {
                let _ = CloseThemeData(self.theme);
            }
        }
    }
}

struct Brush {
    body: u32,
    outer: u32,
    inner: u32,
}

impl Brush {
    fn new(list: &Part, state: LISTITEMSTATES, body: u32, inner: u32) -> Self {
        // The stock raster has a one-pixel gutter, one bright inset rule,
        // then a flat centre. Keep its default brushes for unthemed hosts.
        if let Some(mask) = list.image(state.0, Some(9)) {
            Self {
                outer: mask.data[4],
                inner: mask.data[9 + 4],
                body: mask.data[4 * 9 + 4],
            }
        } else {
            Self {
                outer: body,
                inner,
                body,
            }
        }
    }

    fn draw(&self, out: &mut Paint, r: Rect) {
        if r.right - r.left < 5 || r.bottom - r.top < 5 {
            out.fill(r, self.body);
            return;
        }
        let inset = |n| Rect {
            left: r.left + n,
            top: r.top + n,
            right: r.right - n,
            bottom: r.bottom - n,
        };
        // These are alternative source pixels, not successive overlays.
        out.edge(r, self.outer);
        out.edge(inset(1), self.inner);
        out.fill(inset(2), self.body);
    }
}

pub(crate) struct Theme {
    hot: Brush,
    selected: Brush,
    hot_selected: Brush,
    boxes: [Option<Image>; 2],
}

impl Theme {
    pub(crate) fn new(dpi: u32) -> Self {
        let list = Part::open(dpi, w!("Desktop::ListView"), LVP_LISTITEM.0);
        let button = Part::open(dpi, w!("Button"), BP_CHECKBOX.0);
        Self {
            hot: Brush::new(&list, LISS_HOT, 0x311d272e, 0x65565d63),
            selected: Brush::new(&list, LISS_SELECTED, 0x623b4d5c, 0x896c7984),
            hot_selected: Brush::new(&list, LISS_HOTSELECTED, 0x62274359, 0x895d7282),
            boxes: [CBS_UNCHECKEDNORMAL, CBS_CHECKEDNORMAL].map(|s| button.image(s.0, None)),
        }
    }

    pub(super) fn highlight(&self, out: &mut Paint, frame: &Frame) {
        self.highlight_area(out, frame.bounds, frame.selected, frame.hot)
    }
    pub(crate) fn highlight_area(&self, out: &mut Paint, r: Rect, selected: bool, hot: bool) {
        let brush = match (selected, hot) {
            (true, true) => &self.hot_selected,
            (true, false) => &self.selected,
            _ => &self.hot,
        };
        brush.draw(out, r);
    }

    pub(crate) fn checkbox(&self, checked: bool) -> Option<&Image> {
        self.boxes[usize::from(checked)].as_ref()
    }
}

pub(crate) fn check(out: &mut Paint<'_>, r: Rect, checked: bool, mask: Option<&Image>) {
    let side = r.right - r.left;
    if let Some(mask) = mask {
        if side >= mask.w {
            out.image(mask.view(), r.left, r.top, side, side, 255);
        } else if let Some(part) = r.intersection(out.clip()) {
            // The theme has a one-pixel outline. Map both endpoints
            // when shrinking it, or the right and bottom edges vanish.
            let last = (side - 1).max(1);
            let sample = |n: i32| (n * (mask.w - 1) + last / 2) / last;
            for y in part.top..part.bottom {
                let row = sample(y - r.top) * mask.w;
                for x in part.left..part.right {
                    out.dot(x, y, mask.data[(row + sample(x - r.left)) as usize]);
                }
            }
        }
        return;
    }
    out.fill(r, 0xffffffff);
    out.edge(r, 0xff606060);
    if !checked {
        return;
    }
    for x in side / 6..side - side / 6 {
        let y = side * 7 / 10 - (x - side * 2 / 5).abs();
        for offset in 0..(side / 10).max(1) {
            out.dot(r.left + x, r.top + y + offset, 0xff303030);
        }
    }
}

#[test]
fn mixed_dpi_checkbox_keeps_all_four_edges_on_partial_repaint() {
    let area = Rect {
        left: 252,
        top: 4,
        right: 265,
        bottom: 17,
    };
    let mut mask = Image {
        w: 33,
        h: 33,
        data: vec![0xffffffff; 33 * 33],
    };
    for i in 0..33 {
        for index in [i, 32 * 33 + i, i * 33, i * 33 + 32] {
            mask.data[index] = 0xff303030;
        }
    }
    let mut data = [0; 13 * 13];
    for x in area.left..area.right {
        let clip = Rect {
            left: x,
            right: x + 1,
            ..area
        };
        check(
            &mut Paint::new(area, clip, &mut data),
            area,
            false,
            Some(&mask),
        );
    }
    for (i, pixel) in data.into_iter().enumerate() {
        let edge = matches!(i / 13, 0 | 12) || matches!(i % 13, 0 | 12);
        assert_eq!(pixel, if edge { 0xff303030 } else { 0xffffffff });
    }
}

#[test]
fn desktop_selection_survives_band_and_focus_changes() -> crate::AppResult<()> {
    use super::{Background, Canvas, Images, fade, over, system_color};
    use crate::model::{Desktop, Mods, Point, Screen};
    use windows::Win32::Graphics::Gdi::{COLOR_HIGHLIGHT, COLOR_HOTLIGHT};

    crate::check::menus::private(|| {
        let work = Rect {
            left: 0,
            top: 0,
            right: 180,
            bottom: 160,
        };
        let mut desktop = Desktop::new(vec![Screen {
            id: "test".into(),
            work,
            physical_dpi: 144,
            dpi: 144,
            line_px: 24,
            checkboxes: true,
            labels: vec![vec!["one".into()]],
        }])?;
        let mut canvas = Canvas::new(work, Background::Transparent)?;
        let mut images = Images::stock()?;
        let mut draw = |d: &Desktop, focus| -> crate::AppResult<Image> {
            canvas.draw(d, &mut images, focus)?;
            canvas.check_patches(d, &images, focus, &[work])?;
            Ok(canvas.dib.image())
        };
        let at = |x, y| (y * work.right + x) as usize;
        let tile = desktop.icon_frame(0).bounds;
        let inside = at(tile.left + 9, tile.top + 8);
        let mut pointer = Point { x: 55, y: 40 };
        desktop.move_to(pointer);
        let hot = draw(&desktop, true)?.data[inside];
        desktop.down(pointer, Mods::default());
        desktop.up(pointer);
        let hot_selected = draw(&desktop, true)?.data[inside];
        desktop.leave();
        let single = draw(&desktop, true)?;
        let selected = single.data[inside];
        assert_ne!(selected, hot_selected);
        assert!(selected >> 24 > hot >> 24);
        assert_eq!(selected, single.data[at(tile.left + 9, tile.top)]);
        let line = at(tile.left + 8, tile.top + 1);
        let pair = &single.data[line..line + 2];
        assert_ne!(pair[0], pair[1]);
        assert!(
            pair.iter()
                .all(|&p| p >> 24 < 255 && p >> 24 > selected >> 24)
        );
        let unfocused = draw(&desktop, false)?;
        assert_eq!(unfocused.data[line], unfocused.data[line + 1]);

        desktop.down(Point { x: 150, y: 145 }, Mods::default());
        pointer = Point { x: 1, y: 1 };
        desktop.move_to(pointer);
        let band = draw(&desktop, true)?;
        let checkbox = desktop.icon_frame(0).checkbox.unwrap();
        let white = at(checkbox.left + 2, checkbox.top + 2);
        assert_eq!(band.data[at(1, 2)], system_color(COLOR_HIGHLIGHT));
        assert_eq!(
            band.data[white],
            over(0xffffffff, fade(system_color(COLOR_HOTLIGHT), 70))
        );
        desktop.up(pointer);
        desktop.leave();
        let released = draw(&desktop, true)?;
        assert_eq!(released.data[white], 0xffffffff);
        assert_eq!(released.data[inside], selected);
        assert_eq!(released.data[at(149, 144)], 0x01000000);
        Ok(())
    })
}
