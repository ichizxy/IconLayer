//! Global settings geometry. DIPs are shared by all designs; round shared
//! edges once when projecting them to physical pixels for a host.
use crate::{Design, Mode};
use ui_core::Rect;

pub mod controls;
use controls::*;

pub const BODY_DIP: i32 = 14;
const CLOSE_SPACE: i32 = 52;
const DRAG_GAP: i32 = 12;
const CONTENT_MIN: i32 = 404;
const SIDEBAR_MIN: i32 = 128;
const PICKER_PAD: i32 = 10;
const PICKER_ICON: i32 = 20;
const PICKER_MAX_PAD: i32 = 51;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DipRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub fn rect(left: i32, top: i32, right: i32, bottom: i32) -> DipRect {
    DipRect {
        left,
        top,
        right,
        bottom,
    }
}

/// Local DIP offsets within one design button, if its glyph fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickerIcon {
    pub x: i32,
    pub y: i32,
    pub text_left: i32,
}

/// Physical child bounds after the menu editor supplies its current message.
#[derive(Clone, Copy, Debug)]
pub struct TreeLayout {
    pub tree: Rect,
    pub notice: Rect,
    pub restore: Rect,
    pub row_height: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub dpi: i32,
    pub w: i32,
    pub h: i32,
    header: i32,
    label_widths: [i32; Design::ALL.len()],
}

impl Layout {
    /// Preferred size in a monitor's available area, before window creation.
    pub fn for_work_area(dpi: u32, width: i32, height: i32, header: i32) -> Self {
        let mut l = Self::fit(dpi as i32, width, height, header);
        l.w = l.w.min(672);
        l.h = l.h.min(632);
        l
    }

    /// Project the actual client in pixels, using the shared caption height in DIPs.
    pub fn fit(dpi: i32, x: i32, y: i32, header: i32) -> Self {
        let dpi = dpi.min(x * 96 / 380).min(y * 96 / 312).max(1);
        Self {
            dpi,
            w: x * 96 / dpi,
            h: y * 96 / dpi,
            header,
            label_widths: Design::ALL.map(|d| text_width(d.label())),
        }
    }

    pub fn px(self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }

    pub fn scale(self, r: DipRect) -> Rect {
        Rect {
            left: self.px(r.left),
            top: self.px(r.top),
            right: self.px(r.right),
            bottom: self.px(r.bottom),
        }
    }

    /// Closed control in physical pixels. The scope selector uses the native
    /// selection height, rounded independently from its top edge.
    pub fn bounds(self, id: i32) -> Rect {
        let dip = self.at(id);
        let mut r = self.scale(dip);
        if id == SCOPE {
            r.bottom = r.top + self.px(dip.bottom - dip.top);
        }
        r
    }

    /// Drop-list space is never part of the closed control's hit area.
    pub fn dropdown_height(self, id: i32) -> Option<i32> {
        match id {
            SCOPE => {
                let top = self.search().top;
                Some(self.px(top + 280) - self.px(top))
            }
            FAMILY | POINTS => Some(self.px(260)),
            _ => None,
        }
    }

    pub fn margin(self) -> i32 {
        if self.w >= 600 {
            28
        } else if self.w >= 500 {
            20
        } else {
            14
        }
    }

    // Collapse the navigation before labels, commands or the footer are clipped.
    pub fn sidebar(self) -> bool {
        self.w >= CONTENT_MIN + SIDEBAR_MIN
    }

    pub fn rail(self) -> i32 {
        if self.sidebar() {
            (self.w - CONTENT_MIN).min(152)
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
        self.header
    }

    pub fn footer(self) -> i32 {
        self.h - (self.h / 9).clamp(46, 64)
    }

    pub fn row(self) -> i32 {
        let rows = if self.sidebar() { 7 } else { 6 };
        // Reserve two full segmented rows for mode and material.
        let available = self.footer()
            - self.header
            - 2 * 32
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
        (self.h / 14).max(28).min(available / rows)
    }

    pub fn inline_heading(self) -> bool {
        self.sidebar() && self.h < 492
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

    pub fn options(self) -> DipRect {
        let letter = self.lettering();
        let bottom = letter.top - if self.sidebar() { 0 } else { self.gap() };
        let rows = if self.sidebar() { 3 } else { 2 };
        rect(
            self.left(),
            bottom - rows * self.row(),
            self.w - self.margin(),
            bottom,
        )
    }

    pub fn lettering(self) -> DipRect {
        let bottom = self.footer() - self.gap();
        rect(
            self.left(),
            bottom - 4 * self.row(),
            self.w - self.margin(),
            bottom,
        )
    }

    pub fn preview(self) -> DipRect {
        let gap = self.gap();
        if self.sidebar() {
            let bottom = self.footer() - gap;
            let min_top = self.nav(MENUS).bottom + gap;
            return rect(14, (bottom - 198).max(min_top), self.rail() - 14, bottom);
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

    pub fn search(self) -> DipRect {
        let mut left = self.left() + 136;
        if self.sidebar() {
            // Keep the scope combo clear of the picker column.
            left = left.min(self.picker(FIRST_DESIGN).left - DRAG_GAP + 10);
        }
        let y = self.tabs() + self.menu_gap();
        rect(left, y, self.w - self.margin(), y + 34)
    }

    fn menu_gap(self) -> i32 {
        if self.h >= 420 { 14 } else { 8 }
    }

    pub fn list(self) -> DipRect {
        let gap = self.menu_gap();
        rect(
            self.left(),
            self.search().bottom + gap,
            self.w - self.margin(),
            self.footer() - gap,
        )
    }

    pub fn toolbar_bottom(self) -> i32 {
        self.list().top + if self.h >= 420 { 44 } else { 38 }
    }

    // Keep a 12 DIP drag gap even at 380 DIP. The two leading tabs can
    // omit their icons, never their full, accessible labels.
    fn nav_span(self) -> (i32, i32) {
        let x = match self.w {
            ..400 => 8,
            400..500 => 14,
            _ => 20,
        };
        let width = self.w - CLOSE_SPACE - self.picker_min() - DRAG_GAP - x;
        (x, width.min(204))
    }

    fn nav(self, id: i32) -> DipRect {
        if self.sidebar() {
            let y = self.header + 6 + (id - APPEAR) * 42;
            return rect(10, y, self.rail() - 11, y + 42);
        }
        let pad = (self.tabs() - 32) / 2;
        let (x, width) = self.nav_span();
        let split = x + (width - 30) / 2;
        let (left, right) = if id == APPEAR {
            (x, split)
        } else {
            (split, x + width)
        };
        rect(left, pad, right, self.tabs() - pad)
    }

    pub fn nav_icons(self) -> bool {
        self.sidebar() || self.w >= 436
    }

    fn picker_min(self) -> i32 {
        self.label_widths.iter().sum::<i32>() + PICKER_PAD * self.label_widths.len() as i32
    }

    // Give every label its actual text width and an equal share of the
    // remaining room. Glyphs appear together, regardless of picker order.
    fn picker_pad(self) -> i32 {
        let leading = if self.sidebar() {
            self.left() + 112
        } else {
            self.nav(MENUS).right
        } + DRAG_GAP;
        let spare = self.w - CLOSE_SPACE - leading - self.picker_min();
        (PICKER_PAD + spare / self.label_widths.len() as i32).clamp(PICKER_PAD, PICKER_MAX_PAD)
    }

    fn picker(self, id: i32) -> DipRect {
        let pad = self.picker_pad();
        let i = (id - FIRST_DESIGN) as usize;
        let tail = &self.label_widths[i..];
        let left = self.w - CLOSE_SPACE - tail.iter().sum::<i32>() - tail.len() as i32 * pad;
        let mid = self.header / 2;
        rect(left, mid - 17, left + self.label_widths[i] + pad, mid + 17)
    }

    pub fn picker_icon(self, id: i32) -> Option<PickerIcon> {
        if !(FIRST_DESIGN..=LAST_DESIGN).contains(&id)
            || self.picker_pad() < PICKER_PAD + PICKER_ICON
        {
            return None;
        }
        // Centre in the actual projected width (including fractional-DPI rounding).
        let r = self.bounds(id);
        let text = self.label_widths[(id - FIRST_DESIGN) as usize];
        let x = ((r.right - r.left) * 96 / self.dpi - text - PICKER_ICON) / 2;
        let y = (r.bottom - r.top) * 48 / self.dpi;
        Some(PickerIcon {
            x,
            y,
            text_left: x + PICKER_ICON,
        })
    }

    pub fn size_title(self) -> DipRect {
        let left = self.left() + if self.sidebar() { 0 } else { 14 };
        let row = self.at(SYSTEM);
        rect(left, row.top, row.left - 4, row.bottom)
    }

    // Leading labels share a column in the property sheet.
    fn fields(self) -> (i32, i32, i32) {
        let card = self.lettering();
        if self.sidebar() {
            (card.left, card.left + 104, card.right)
        } else {
            let name = self.preview().right + if self.w >= 500 { 20 } else { 12 };
            (name, name + 42, card.right - 14)
        }
    }

    fn field_y(self, row: i32) -> i32 {
        let card = self.lettering();
        card.top + (2 * row + 1) * (card.bottom - card.top) / 8
    }

    fn switch(self, id: i32) -> DipRect {
        let card = self.options();
        if self.sidebar() {
            let top = card.top + self.row() * (1 + id - BADGES);
            return rect(card.left - 8, top + 1, card.right + 8, top + self.row() - 2);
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
    fn menu_row(self, id: i32) -> DipRect {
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
                MATERIALS.len() as i32,
                (start + bottom + self.gap()) / 2,
                bottom,
            )
        } else {
            (
                id - DAY,
                Mode::ALL.len() as i32,
                start,
                (start + bottom - self.gap()) / 2,
            )
        };
        let edge = |i| left + i * (right - left) / count;
        let h = (end - top).min(36);
        let y = (top + end - h) / 2;
        rect(edge(index), y, edge(index + 1), y + h)
    }

    pub fn at(self, id: i32) -> DipRect {
        let m = self.left();
        let end = self.w - self.margin();
        let mid = (self.footer() + self.h) / 2;
        match id {
            // Adjacent native hit targets are the viewports of one rail.
            APPEAR | MENUS => self.nav(id),
            FIRST_DESIGN..=LAST_DESIGN => self.picker(id),
            DAY..=NATIVE | DEFAULT_BG..=GLASS => self.menu_row(id),
            SYSTEM..=LARGE => {
                let (_, field, x) = self.fields();
                let start = if self.sidebar() {
                    field
                } else {
                    field.min(x - 204)
                };
                // The four-character first label needs the longest slot
                // even when the sheet grows past the original 576 DIP.
                let width = x - start;
                let count = SIZES.len() as i32;
                let slot = ((width - 84) / (count - 1)).min((width - 40) / count);
                let half = (self.row() / 2 - 3).clamp(9, 16);
                let y = self.options().top + self.row() / 2;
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
                        let edge = |i| field + i * (right - field) / LABELS.len() as i32;
                        (edge(id - PLAIN), edge(id - PLAIN + 1))
                    }
                };
                rect(l, y - half, r, y + half)
            }
            SCOPE | SEARCH => {
                let edit = self.search();
                if id == SCOPE {
                    rect(m, edit.top, edit.left - 10, edit.bottom)
                } else {
                    rect(
                        edit.left + 32,
                        edit.top + 6,
                        edit.right - 8,
                        edit.bottom - 4,
                    )
                }
            }
            RESET => rect(m - 8, mid - 17, m + 114, mid + 17),
            NEW_FOLDER..=MORE => {
                let mid = (self.list().top + self.toolbar_bottom()) / 2;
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
            TREE | NOTICE | RESTORE => {
                let list = self.list();
                match id {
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
                    _ => rect(
                        list.right - 122,
                        list.bottom - 44,
                        list.right - 12,
                        list.bottom - 10,
                    ),
                }
            }
            WALLPAPER_BLUR => {
                let left = m - 8;
                let right = (self.at(SAVE).left - 10).min(left + 168);
                rect(left, mid - 17, right, mid + 17)
            }
            SAVE => rect(end - 198, mid - 17, end - 104, mid + 17),
            CANCEL => rect(end - 94, mid - 17, end, mid + 17),
            _ => DipRect::default(),
        }
    }

    /// The notice can replace the tree entirely (empty) or precede its rows.
    /// Feedback takes the same slot; only unknown items need a restore action.
    pub fn tree(self, message: Option<&str>, empty: bool, restore: bool) -> TreeLayout {
        let mut tree = self.at(TREE);
        let mut area = self.at(NOTICE);
        let mut button = self.at(RESTORE);
        if let Some(text) = message {
            if restore {
                area.right = button.left - 12;
            }
            let lines = if text_width(text) > area.right - area.left {
                2
            } else {
                1
            };
            let center = if empty {
                (tree.top + tree.bottom) / 2
            } else {
                tree.top + 8 + lines * 10
            };
            area.top = center - lines * 10;
            area.bottom = center + lines * 10 + 3;
            button.top = center - 17;
            button.bottom = center + 17;
            tree.top = area.bottom.max(button.bottom) + 4;
        }
        // Keep the last visible checkbox and label whole on fractional rows.
        let tree = self.scale(tree);
        let available = tree.bottom - tree.top;
        let ideal = self.px(34).max(1);
        let rows = ((available + ideal - 1) / ideal).max(1);
        TreeLayout {
            tree,
            notice: self.scale(area),
            restore: self.scale(button),
            row_height: (available / rows).max(self.px(25)),
        }
    }
}

fn text_width(text: &str) -> i32 {
    text.chars().count() as i32 * BODY_DIP
}

#[cfg(test)]
mod tests;
