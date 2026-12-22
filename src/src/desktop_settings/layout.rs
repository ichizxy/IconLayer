//! Global settings geometry. DIPs are shared by all designs; round shared
//! edges once when projecting them to physical pixels for a host.
use crate::Theme;
use ui_core::Rect;

pub mod controls;
use controls::*;

pub const BODY_DIP: i32 = 14;
const CLOSE_SPACE: i32 = 52;
const DRAG_GAP: i32 = 12;
const CONTENT_MIN: i32 = 404;
const SIDEBAR_MIN: i32 = 128;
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
    archives: bool,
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
            archives: false,
        }
    }

    pub fn with_archives(mut self) -> Self {
        self.archives = true;
        self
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
            FAMILY | POINTS | ICON_SCOPE => Some(self.px(260)),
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

    fn option_rows(self) -> i32 {
        if self.sidebar() { 5 } else { 4 }
    }

    pub fn row(self) -> i32 {
        let rows = self.option_rows() + 4;
        let space = self.footer() - self.header - self.gap() * if self.sidebar() { 2 } else { 3 };
        (space / rows).min(64)
    }

    fn gap(self) -> i32 {
        (self.h / 40 - 4).clamp(5, 10)
    }

    pub fn options(self) -> DipRect {
        let letter = self.lettering();
        let bottom = letter.top - if self.sidebar() { 0 } else { self.gap() };
        let rows = self.option_rows();
        rect(
            self.left(),
            bottom - rows * self.row(),
            self.w - self.margin(),
            bottom,
        )
    }

    pub fn lettering(self) -> DipRect {
        let count = self.option_rows() + 4;
        let bottom = (self.footer() + self.header + count * self.row()) / 2;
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
            let min_top = self
                .nav(if self.archives { ARCHIVES } else { MENUS })
                .bottom
                + gap;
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

    fn menu_option(self, id: i32) -> DipRect {
        let left = self.left();
        let right = self.w - self.margin();
        let inline = self.h < 380;
        let top = self.tabs() + if inline { 4 } else { self.menu_gap() };
        match id {
            ORGANIZE if inline => rect(left - 8, top, left + 116, top + 26),
            DESKTOP_SUBMENU if inline => rect(left + 120, top, right + 8, top + 26),
            ORGANIZE => rect(left - 8, top, right + 8, top + 40),
            _ => rect(left - 8, top + 40, right + 8, top + 80),
        }
    }

    pub fn search(self) -> DipRect {
        let left = self.left() + 136;
        let y = self.menu_option(DESKTOP_SUBMENU).bottom + self.menu_gap();
        rect(left, y, self.w - self.margin(), y + 34)
    }

    fn menu_gap(self) -> i32 {
        if self.h >= 420 {
            14
        } else if self.h < 340 {
            4
        } else {
            8
        }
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
        self.list().top
            + if self.h >= 420 {
                44
            } else if self.h < 340 {
                32
            } else {
                38
            }
    }

    // Keep a 12 DIP drag gap even at 380 DIP. The three tabs can
    // omit their icons, never their full, accessible labels.
    fn nav_span(self) -> (i32, i32) {
        let x = match self.w {
            ..400 => 8,
            400..500 => 14,
            _ => 20,
        };
        let width = self.w - CLOSE_SPACE - DRAG_GAP - x;
        (x, width.min(296))
    }

    fn nav(self, id: i32) -> DipRect {
        if self.sidebar() {
            let row = if self.archives {
                ((self.footer() - self.header - 74) / 4).clamp(32, 42)
            } else {
                42
            };
            let y = self.header + 6 + (id - APPEAR) * row;
            return rect(10, y, self.rail() - 11, y + row);
        }
        let pad = (self.tabs() - 32) / 2;
        let (x, width) = self.nav_span();
        if self.archives {
            let span = self.w - CLOSE_SPACE - DRAG_GAP - x;
            let step = (span - 56) / 4;
            let left = x + (id - APPEAR) * step + if id == ARCHIVES { 28 } else { 0 };
            return rect(
                left,
                pad,
                left + step + if id >= MENUS { 28 } else { 0 },
                self.tabs() - pad,
            );
        }
        let slot = (width - 30) / 3;
        let left = x + (id - APPEAR) * slot;
        let right = if id == MENUS { x + width } else { left + slot };
        rect(left, pad, right, self.tabs() - pad)
    }

    pub fn nav_icons(self) -> bool {
        self.sidebar() || self.w >= if self.archives { 460 } else { 436 }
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
            let top = card.top + self.row() * (3 + id - BADGES);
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
        rect(left, card.bottom - self.row() + 1, right, card.bottom - 2)
    }

    // Reserve both options even when the selected package hides them.
    fn theme_option(self, id: i32, count: i32) -> DipRect {
        // Keep one row through four packages. Balance longer registries
        // across rows so the last row never contains a single orphan.
        let rows = if count <= 4 { 1 } else { (count + 2) / 3 };
        let left = self.left();
        let right = self.w - self.margin();
        let space = self.footer() - self.tabs();
        // Reserve an always-visible renderer row, even for system-following themes.
        let dense = space < 52 * rows + 112;
        let gap = if dense { 2 } else { self.gap() * 2 };
        let row_gap = if dense { 4 } else { 8 };
        let top = self.tabs() + gap;
        let line = if dense { 30 } else { 36 };
        let available = space - 3 * gap - line - 40;
        let inline = available - gap - 36 < 44 * rows + row_gap * (rows - 1);
        let extra = if inline { 0 } else { 36 + gap };
        let height = (available - extra).min(256 * rows);
        let renderer = top + height + gap;
        let field = left + if right - left >= 400 { 104 } else { 78 };
        if matches!(id, RENDERER_TITLE..=CUSTOM_MENU) {
            let start = field;
            let mid = start + (right - start + 52) / 2;
            let bottom = renderer + line;
            return match id {
                RENDERER_TITLE => rect(left, renderer, start - 4, bottom),
                WINDOWS_MENU => rect(start, renderer, mid, bottom),
                _ => rect(mid, renderer, right, bottom),
            };
        }
        if matches!(id, DAY | NIGHT | WALLPAPER_BLUR) {
            let y = renderer + line + gap;
            // One compact group, not a separate caption beneath each card.
            let center = (left + right) / 2;
            let (start, end) = if inline {
                (left, center - 12)
            } else {
                (field, right)
            };
            let mid = (start + end) / 2;
            return match id {
                DAY => rect(start, y, mid, y + 36),
                NIGHT => rect(mid, y, end, y + 36),
                _ => {
                    let x = if inline { end + 16 } else { left - 8 };
                    rect(x, y + extra, right + 8, y + extra + 40)
                }
            };
        }
        let gutter = if self.w >= 600 { 12 } else { 8 };
        let index = id - FIRST_THEME;
        let row = index * rows / count;
        let first = |r| (r * count + rows - 1) / rows;
        let column = index - first(row);
        let columns = first(row + 1) - first(row);
        let x = |i| left + i * (right - left + gutter) / columns;
        let y = |i| top + i * (height + row_gap) / rows;
        rect(
            x(column),
            y(row),
            x(column + 1) - gutter,
            y(row + 1) - row_gap,
        )
    }

    pub fn icon_row(self) -> i32 {
        ((self.footer() - self.tabs()) / 9).min(52)
    }
    pub fn icon_preview(self) -> DipRect {
        rect(
            self.left(),
            self.tabs() + 2,
            self.w - self.margin(),
            self.footer() - 7 * self.icon_row() - 2,
        )
    }
    pub fn archive_status(self, with_folder: bool) -> DipRect {
        let end = self.w - self.margin();
        if with_folder {
            rect(
                self.left(),
                self.footer() - 48,
                self.at(OPEN_ARCHIVE_FOLDER).left - 10,
                self.footer() - 4,
            )
        } else {
            rect(self.left(), self.footer() - 56, end, self.footer() - 4)
        }
    }

    pub fn at(self, id: i32) -> DipRect {
        let m = self.left();
        let end = self.w - self.margin();
        let mid = (self.footer() + self.h) / 2;
        match id {
            // Adjacent native hit targets are the viewports of one rail.
            APPEAR..=ARCHIVES => self.nav(id),
            HISTORY => rect(m, self.tabs() + 10, end, self.footer() - 64),
            STATUS => self.archive_status(true),
            OPEN_ARCHIVE_FOLDER => rect(end - 112, self.footer() - 55, end, self.footer() - 21),
            // Neither action shares a hit target with its confirmation.
            CREATE_ARCHIVE | CONFIRM_LOAD | CONFIRM_DELETE => {
                rect(m, mid - 17, (m + 112).min(end - 272), mid + 17)
            }
            DELETE_ARCHIVE => rect(end - 262, mid - 17, end - 208, mid + 17),
            LOAD_ARCHIVE => self.at(SAVE),
            FIRST_THEME..=LAST_THEME
            | RENDERER_TITLE..=CUSTOM_MENU
            | DAY
            | NIGHT
            | WALLPAPER_BLUR => self.theme_option(id, Theme::ALL.len() as i32),
            SYSTEM..=LARGE => {
                let (_, field, x) = self.fields();
                let start = if self.sidebar() {
                    field
                } else {
                    field.min(x - 248)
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
            GRID_SYSTEM..=GRID_CUSTOM => {
                let first = self.at(SYSTEM);
                let width = self.at(LARGE).right - first.left;
                // Leave 4 and 3 ideographs for the end segments, 2 inside.
                let edge = |i| {
                    first.left
                        + i * (width - 42) / 5
                        + if i == 5 {
                            42
                        } else if i > 0 {
                            28
                        } else {
                            0
                        }
                };
                let i = id - GRID_SYSTEM;
                rect(
                    edge(i),
                    first.top + self.row(),
                    edge(i + 1),
                    first.bottom + self.row(),
                )
            }
            GRID_WIDTH | GRID_HEIGHT => {
                let first = self.at(SYSTEM);
                let end = self.at(LARGE).right;
                let middle = (first.left + end) / 2;
                let (left, right) = if id == GRID_WIDTH {
                    (first.left, middle - 8)
                } else {
                    (middle + 8, end)
                };
                rect(
                    left + 20,
                    first.top + 2 * self.row(),
                    right - 32,
                    first.bottom + 2 * self.row(),
                )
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
            ORGANIZE..=DESKTOP_SUBMENU => self.menu_option(id),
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
            ICONS => rect(m, mid - 17, m + 112, mid + 17),
            ICON_SCOPE => rect(m, mid - 17, (end - 258).min(m + 254), mid + 17),
            ICON_RESET => rect(end - 256, mid - 17, end - 202, mid + 17),
            ADJUST => {
                let r = self.at(SHAPE_END);
                rect(r.right + 5, r.top, end, r.bottom)
            }
            SHAPE..=PICK => {
                let (i, &(a, b, _)) = STYLE_GROUPS
                    .iter()
                    .enumerate()
                    .find(|(_, (a, b, _))| (*a..=*b).contains(&id))
                    .unwrap();
                let row = self.icon_row();
                let y = self.footer() - (7 - i as i32) * row + row / 2;
                let half = (row / 2 - 1).min(17);
                let start = m + if end - m >= 400 { 96 } else { 68 };
                let end = if a == SHAPE { end - 58 } else { end };
                let edge = |k: i32| start + (end - start) * (k - a) / (b - a + 1);
                rect(edge(id), y - half, edge(id + 1), y + half)
            }
            OPACITY | RADIUS => {
                let x = (m + end) / 2;
                let y = self.footer() - self.icon_row() / 2;
                let h = (self.icon_row() / 2 - 1).min(17);
                if id == OPACITY {
                    rect(m + 62, y - h, x - 42, y + h)
                } else {
                    rect(x + 72, y - h, end - 36, y + h)
                }
            }
            RESET => rect(m - 8, mid - 17, m + 114, mid + 17),
            ADD_ITEM..=MORE => {
                let mid = (self.list().top + self.toolbar_bottom()) / 2;
                let (left, right) = match (self.toolbar_icons(), id) {
                    (true, ADD_ITEM) => (m + 6, m + 124),
                    (true, GROUP) => (m + 126, m + 232),
                    (true, MOVE) => (end - 170, end - 80),
                    (true, _) => (end - 78, end - 6),
                    (false, ADD_ITEM) => (m + 6, m + 98),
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
                tree.top + if self.h < 340 && lines == 2 { 2 } else { 8 } + lines * 10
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
