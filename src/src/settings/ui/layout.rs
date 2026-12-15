//! The desktop window may span screens. Open on the pointer's monitor, then
//! recalculate in DIPs on each DPI change. The native tree owns scrolling.
use super::*;
use ui_core::Family;

use frame::{EXTRA, HEADER, STYLE};

const PICKER_SLOT: i32 = 2 * 14 + 10;
const LONG_LABEL: i32 = 14; // Extra character in the Deck label.
const CLOSE_SPACE: i32 = 52;
const DRAG_GAP: i32 = 12;

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub dpi: i32,
    pub w: i32,
    pub h: i32,
    pub design: Design,
}

pub(super) fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

impl Layout {
    pub fn new(dpi: u32, work: RECT) -> AppResult<Self> {
        let mut l = Self::fit(dpi as i32, work.right - work.left, work.bottom - work.top);
        l.w = l.w.min(672);
        l.h = l.h.min(632);
        Ok(l)
    }

    pub fn fit(dpi: i32, x: i32, y: i32) -> Self {
        let dpi = dpi.min(x * 96 / 380).min(y * 96 / 312).max(1);
        Self {
            dpi,
            w: x * 96 / dpi,
            h: y * 96 / dpi,
            design: Design::default(),
        }
    }

    pub fn styled(self, design: Design) -> Self {
        Self { design, ..self }
    }

    pub fn px(self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }

    pub fn scale(self, r: RECT) -> RECT {
        rect(
            self.px(r.left),
            self.px(r.top),
            self.px(r.right),
            self.px(r.bottom),
        )
    }

    pub fn margin(self) -> i32 {
        if self.frosted() && self.w >= 600 {
            28
        } else if self.w >= 500 {
            20
        } else {
            14
        }
    }

    pub fn frosted(self) -> bool {
        theme::frosted(self.design)
    }

    // Reserve enough width for the unabridged menu commands, font fields
    // and all four material swatches before allocating a second column.
    pub fn sidebar(self) -> bool {
        (self.design.family() == Family::Index && self.w >= 490)
            || (self.frosted() && self.w >= 532)
    }

    pub fn banks(self) -> bool {
        self.design.family() == Family::Deck && self.w >= 490
    }

    fn sidebar_width(self) -> i32 {
        if self.frosted() {
            (self.w - 404).clamp(128, 152)
        } else {
            (self.w - 390).clamp(100, 126)
        }
    }

    pub fn rail(self) -> i32 {
        if self.sidebar() {
            self.sidebar_width()
        } else {
            0
        }
    }

    pub fn left(self) -> i32 {
        self.rail() + self.margin()
    }

    pub fn toolbar_icons(self) -> bool {
        self.w - self.margin() - self.left() >= 412
    }

    pub fn tabs(self) -> i32 {
        HEADER
    }
    pub fn footer(self) -> i32 {
        self.h - (self.h / 9).clamp(46, 64)
    }
    pub fn row(self) -> i32 {
        let rows = if self.sidebar() { 8 } else { 7 };
        // Reserve one 32 DIP mode selector even on short work areas.
        let available = self.footer()
            - HEADER
            - 32
            - if self.sidebar() {
                2 * self.gap()
            } else {
                3 * self.gap()
            }
            - self.heading()
            - if self.inline_heading() {
                self.gap()
            } else {
                self.heading()
            };
        // A segmented pair needs two full rows; other designs can
        // compress the second row into small material swatches.
        if self.frosted() {
            (self.h / 14).max(28).min((available - 32) / (rows - 1))
        } else {
            (self.h / 15).max(28).min(available / rows)
        }
    }
    pub fn inline_heading(self) -> bool {
        self.sidebar() && (!self.frosted() || self.h < 492)
    }

    pub fn heading(self) -> i32 {
        if self.h < 410 {
            self.gap()
        } else {
            self.h / 16
        }
    }

    fn gap(self) -> i32 {
        (self.h / 40 - 4).clamp(5, 10)
    }

    pub fn options(self) -> RECT {
        let letter = self.lettering();
        if self.banks() {
            return rect(
                self.left(),
                letter.top,
                letter.left - self.gap(),
                letter.bottom,
            );
        }
        let bottom = letter.top - if self.sidebar() { 0 } else { self.gap() };
        let rows = if self.sidebar() { 3 } else { 2 };
        rect(
            self.left(),
            bottom - rows * self.row(),
            self.w - self.margin(),
            bottom,
        )
    }

    pub fn lettering(self) -> RECT {
        let bottom = self.footer() - self.gap();
        let (left, rows) = if self.banks() {
            (self.left() + self.w / 3 + self.gap(), 6)
        } else {
            (self.left(), 4)
        };
        rect(
            left,
            bottom - rows * self.row(),
            self.w - self.margin(),
            bottom,
        )
    }

    pub fn preview(self) -> RECT {
        let gap = self.gap();
        if self.sidebar() {
            let bottom = self.footer() - gap;
            let min_top = self.nav(MENUS).bottom + gap;
            if self.frosted() {
                let inset = 14;
                return rect(
                    inset,
                    (bottom - 198).max(min_top),
                    self.rail() - inset,
                    bottom,
                );
            }
            return rect(6, (bottom - 116).max(min_top), self.rail() - 6, bottom);
        }
        if self.banks() {
            let card = self.options();
            return rect(
                card.left + gap,
                card.top + gap,
                card.right - gap,
                card.top + 3 * self.row() - 2,
            );
        }
        let card = self.lettering();
        let left = card.left + gap;
        rect(
            left,
            card.top + gap,
            left + (card.right - card.left) / 3,
            card.bottom - gap,
        )
    }

    pub fn search(self) -> RECT {
        let (left, gap) = if self.sidebar() && !self.frosted() {
            (self.left(), 2)
        } else {
            let mut left = self.left() + 136;
            if self.sidebar() {
                // The scope combo ends 10 DIP before this field. Keep it
                // clear of the picker column on short, two-column layouts.
                left = left.min(self.picker(FIRST_DESIGN).left - DRAG_GAP + 10);
            }
            (left, if self.h >= 420 { 14 } else { 8 })
        };
        let y = self.tabs() + gap;
        rect(left, y, self.w - self.margin(), y + 34)
    }

    pub fn list(self) -> RECT {
        let gap = if self.design.family() == Family::Index {
            6
        } else if self.h >= 420 {
            14
        } else {
            8
        };
        rect(
            self.left(),
            self.search().bottom + gap,
            self.w - self.margin(),
            self.footer() - gap,
        )
    }

    pub fn toolbar_bottom(self) -> i32 {
        self.list().top
            + if self.h >= 420 && self.design.family() != Family::Index {
                44
            } else {
                38
            }
    }

    // Keep a 12 DIP drag gap even at 380 DIP. The two leading tabs can
    // omit their icons, never their full, accessible labels.
    fn nav_span(self) -> (i32, i32) {
        let x = match self.w {
            ..400 => 8,
            400..500 => 14,
            _ => 20,
        };
        let picker = PICKER_SLOT * Design::ALL.len() as i32 + LONG_LABEL;
        (x, (self.w - CLOSE_SPACE - picker - DRAG_GAP - x).min(204))
    }

    fn nav(self, id: i32) -> RECT {
        if self.sidebar() {
            let y = HEADER + 6 + (id - APPEAR) * 42;
            let inset = if self.frosted() { 10 } else { 0 };
            return rect(inset, y, self.rail() - 1 - inset, y + 42);
        }
        let pad = if self.design.family() == Family::Island {
            (self.tabs() - 32).clamp(0, 20) / 2
        } else {
            0
        };
        let (x, width) = self.nav_span();
        let split = x + (width - 30) / 2;
        let (left, right) = if id == APPEAR {
            (x, split)
        } else {
            (split, x + width)
        };
        rect(left, pad, right, self.tabs() - pad)
    }

    // Fixed radio hit boxes make design comparison a single continuous
    // gesture. Neither swapping pages nor moving the nav changes this rail.
    fn picker(self, id: i32) -> RECT {
        let right = self.w - CLOSE_SPACE;
        let count = Design::ALL.len() as i32;
        // Identical coordinates in all designs, clearing both the close
        // button and the widest possible leading nav / scope picker.
        let (x, width) = self.nav_span();
        let mut leading = x + width + DRAG_GAP;
        if self.w >= 490 {
            let rail = (self.w - 390).clamp(100, 126);
            leading = leading.max(rail + 20 + 126 + DRAG_GAP);
        }
        if self.w >= 532 {
            let rail = (self.w - 404).clamp(128, 152);
            let margin = if self.w >= 600 { 28 } else { 20 };
            leading = leading.max(rail + margin + 112 + DRAG_GAP);
        }
        let unit = ((right - leading - LONG_LABEL) / count).clamp(PICKER_SLOT, 79);
        let mid = HEADER / 2;
        let half = 17;
        let edge = |i| right - (count - i) * unit - if i <= 1 { LONG_LABEL } else { 0 };
        let i = id - FIRST_DESIGN;
        rect(edge(i), mid - half, edge(i + 1), mid + half)
    }

    pub fn size_title(self) -> RECT {
        let card = self.options();
        let left = if self.sidebar() && self.frosted() {
            self.left()
        } else if self.banks() {
            self.lettering().left + 12
        } else {
            card.left + 14
        };
        let row = self.at(SYSTEM);
        rect(left, row.top, row.left - 4, row.bottom)
    }

    // Leading labels share a column in the property sheet and control bank.
    fn fields(self) -> (i32, i32, i32) {
        let card = self.lettering();
        if self.sidebar() && self.frosted() {
            (card.left, card.left + 104, card.right)
        } else if self.banks() || self.sidebar() {
            let pad = if self.banks() { 12 } else { 14 };
            (card.left + pad, card.left + pad + 68, card.right - pad)
        } else {
            let name = self.preview().right + if self.w >= 500 { 20 } else { 12 };
            (name, name + 42, card.right - 14)
        }
    }

    fn field_y(self, row: i32) -> i32 {
        let card = self.lettering();
        card.top + (2 * row + 1) * (card.bottom - card.top) / 8
    }

    fn switch(self, id: i32) -> RECT {
        let card = self.options();
        if self.banks() || self.sidebar() {
            let start = if self.banks() { 3 } else { 1 };
            let top = card.top + self.row() * (start + id - BADGES);
            let edge = if self.frosted() { -8 } else { 6 };
            return rect(
                card.left + edge,
                top + 1,
                card.right - edge,
                top + self.row() - 2,
            );
        }
        if id == SHOW_LABELS {
            let top = self.lettering().top;
            return rect(
                self.fields().0 - 8,
                top + 2,
                card.right - 6,
                top + self.row() - 1,
            );
        }
        let mid = self.w / 2;
        let (left, right) = if id == BADGES {
            (card.left + 6, mid)
        } else {
            (mid + 1, card.right - 6)
        };
        rect(left, card.top + self.row() + 1, right, card.bottom - 2)
    }

    // The two menu rows share the same text column and continuous
    // native radio geometry as the desktop size and label style.
    fn menu_row(self, id: i32) -> RECT {
        let start = self.tabs()
            + if self.inline_heading() {
                self.gap()
            } else {
                self.heading()
            };
        let bottom = self.options().top - self.heading();
        let left = if self.sidebar() {
            self.fields().1
        } else {
            self.left() + 58
        };
        let right = self.w - self.margin();
        let (index, count, top, end) = if id >= DEFAULT_BG {
            (
                id - DEFAULT_BG,
                4,
                (start + bottom + self.gap()) / 2,
                bottom,
            )
        } else {
            (id - DAY, 3, start, (start + bottom - self.gap()) / 2)
        };
        let edge = |i| left + i * (right - left) / count;
        let h = (end - top).min(36);
        let y = (top + end - h) / 2;
        rect(edge(index), y, edge(index + 1), y + h)
    }

    pub fn at(self, id: i32) -> RECT {
        let m = self.left();
        let end = self.w - self.margin();
        let card = self.options();
        let mid = (self.footer() + self.h) / 2;
        let edit = self.search();
        let list = self.list();
        match id {
            // Adjacent native hit targets are the viewports of one rail.
            APPEAR | MENUS => self.nav(id),
            FIRST_DESIGN..=LAST_DESIGN => self.picker(id),
            DAY..=NATIVE | DEFAULT_BG..=GLASS => {
                if self.frosted() {
                    return self.menu_row(id);
                }
                let bottom = card.top - self.heading();
                let gap = if self.w >= 500 { 10 } else { 6 };
                let (i, count, left, top, bottom) = if id >= DEFAULT_BG {
                    let left = m + 46;
                    (id - DEFAULT_BG, 4, left, bottom - self.row(), bottom)
                } else {
                    let spacing = self.gap();
                    (
                        id - DAY,
                        3,
                        m,
                        self.tabs()
                            + if self.inline_heading() {
                                spacing
                            } else {
                                self.heading()
                            },
                        bottom - self.row() - spacing,
                    )
                };
                let x = |col| left + col * (end - left + gap) / count;
                rect(x(i), top, x(i + 1) - gap, bottom)
            }
            SYSTEM..=LARGE => {
                let (_, field, x) = self.fields();
                let start = if self.banks() || self.sidebar() {
                    field
                } else {
                    field.min(x - 204)
                };
                // The four-character first label needs the longest slot
                // even when the sheet grows past the original 576 DIP.
                let width = x - start;
                let slot = ((width - 84) / 3).min((width - 40) / 4);
                let half = (self.row() / 2 - 3).clamp(9, 16);
                let y = if self.banks() {
                    self.field_y(0)
                } else {
                    card.top + self.row() / 2
                };
                let right = x - (LARGE - id) * slot;
                let left = if id == SYSTEM { start } else { right - slot };
                rect(left, y - half, right, y + half)
            }
            BADGES | CHECKS | SHOW_LABELS => self.switch(id),
            FAMILY..=PLATE_TITLE | PLAIN..=DARK => {
                let (left, field, right) = self.fields();
                let row = match id {
                    FAMILY | FAMILY_TITLE => 1,
                    POINTS | POINTS_TITLE => 2,
                    _ => 3,
                };
                let y = self.field_y(row);
                // A native combo needs the 14 DIP selection plus its border
                // even when the system paints it in high contrast.
                let min = if matches!(id, FAMILY | POINTS) { 10 } else { 9 };
                let half = (self.row() / 2 - 2).clamp(min, 16).min(self.row() / 2);
                let (l, r) = match id {
                    FAMILY_TITLE..=PLATE_TITLE => (left, field - 4),
                    FAMILY | POINTS => (field, right),
                    _ => {
                        let edge = |i| field + i * (right - field) / 3;
                        (edge(id - PLAIN), edge(id - PLAIN + 1))
                    }
                };
                rect(l, y - half, r, y + half)
            }
            SCOPE => {
                let y = if self.sidebar() && !self.frosted() {
                    (self.tabs() - 34) / 2
                } else {
                    edit.top
                };
                let (left, right) = if self.sidebar() && !self.frosted() {
                    let right = (m + 126).min(self.picker(FIRST_DESIGN).left - DRAG_GAP);
                    (m.min(right - 112), right)
                } else {
                    (m, edit.left - 10)
                };
                rect(left, y, right, y + 280)
            }
            SEARCH => rect(
                edit.left + 32,
                edit.top + 6,
                edit.right - 8,
                edit.bottom - 4,
            ),
            RESET => {
                let x = if self.frosted() { m } else { self.margin() };
                rect(x - 8, mid - 17, x + 114, mid + 17)
            }
            NEW_FOLDER..=MORE => {
                let mid = (list.top + self.toolbar_bottom()) / 2;
                if self.design.family() == Family::Deck {
                    // Four equally spaced transport keys over the list.
                    let edge = |i| m + 6 + (end - m - 12) * i / 4;
                    let i = id - NEW_FOLDER;
                    return rect(edge(i) + 1, mid - 16, edge(i + 1) - 1, mid + 16);
                }
                let (left, right) = match (self.toolbar_icons(), id) {
                    (true, NEW_FOLDER) => (m + 6, m + 124),
                    (true, GROUP) => (m + 126, m + 232),
                    (true, MOVE) => (end - 170, end - 80),
                    (true, _) => (end - 78, end - 6),
                    (false, NEW_FOLDER) => (m + 6, m + 98),
                    (false, GROUP) => (m + 100, m + 178),
                    (false, MOVE) => (end - 146, end - 70),
                    (false, _) => (end - 68, end - 6),
                };
                rect(left, mid - 16, right, mid + 16)
            }
            TREE => rect(
                list.left + 6,
                self.toolbar_bottom() + 4,
                list.right - 6,
                list.bottom - 6,
            ),
            NOTICE => rect(
                list.left + 14,
                list.bottom - 46,
                list.right - 14,
                list.bottom - 6,
            ),
            RESTORE => rect(
                list.right - 122,
                list.bottom - 44,
                list.right - 12,
                list.bottom - 10,
            ),
            WALLPAPER_BLUR => {
                let left = m - 8;
                let right = (self.at(SAVE).left - 10).min(left + 168);
                rect(left, mid - 17, right, mid + 17)
            }
            SAVE => rect(end - 198, mid - 17, end - 104, mid + 17),
            CANCEL => rect(end - 94, mid - 17, end, mid + 17),
            _ => RECT::default(),
        }
    }
}

pub(super) struct Placement {
    pub layout: Layout,
    pub area: RECT,
}

impl Placement {
    pub fn monitor(suggested: Option<(u32, RECT)>) -> AppResult<Self> {
        unsafe {
            let (dpi, monitor) = if let Some((dpi, r)) = suggested {
                (dpi, MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST))
            } else {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                let (mut dpi, mut y) = (0, 0);
                GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut y).map_err(error)?;
                (dpi, mon)
            };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok().map_err(error)?;
            Self::on(dpi, info.rcWork, suggested.map(|(_, r)| r))
        }
    }

    pub fn on(dpi: u32, work: RECT, suggested: Option<RECT>) -> AppResult<Self> {
        let layout = Layout::new(dpi, work)?;
        let (w, h) = (layout.px(layout.w), layout.px(layout.h));
        let (x, y) = suggested.map(|r| (r.left, r.top)).unwrap_or_else(|| {
            (
                (work.left + work.right - w) / 2,
                (work.top + work.bottom - h) / 2,
            )
        });
        let x = x.clamp(work.left, (work.right - w).max(work.left));
        let y = y.clamp(work.top, (work.bottom - h).max(work.top));
        Ok(Self {
            layout,
            area: rect(x, y, x + w, y + h),
        })
    }

    pub fn create(&self, owner: HWND) -> AppResult<HWND> {
        let r = self.area;
        unsafe {
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(None).map_err(error)?.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(error)?,
                lpszClassName: CLASS,
                lpfnWndProc: Some(dialog_proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(error(windows::core::Error::from_thread()));
            }
            CreateWindowExW(
                EXTRA,
                CLASS,
                w!("桌面管理设置"),
                STYLE,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                Some(owner),
                None,
                Some(class.hInstance),
                None,
            )
            .map_err(error)
        }
    }
}
