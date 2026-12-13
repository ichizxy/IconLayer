//! The desktop window may span screens. Open on the pointer's monitor, then
//! recalculate in DIPs on each DPI change. The native tree owns scrolling.
use super::*;

const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_CLIPCHILDREN.0);
const EXTRA: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_APPWINDOW.0 | WS_EX_DLGMODALFRAME.0);

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub dpi: i32,
    pub w: i32,
    pub h: i32,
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
        let mut frame = RECT::default();
        unsafe { AdjustWindowRectExForDpi(&mut frame, STYLE, false, EXTRA, dpi) }.map_err(error)?;
        let x = work.right - work.left - (frame.right - frame.left);
        let y = work.bottom - work.top - (frame.bottom - frame.top);
        let dpi = (dpi as i32).min(x * 96 / 380).min(y * 96 / 312).max(1);
        Ok(Self {
            dpi,
            w: (x * 96 / dpi).min(576),
            h: (y * 96 / dpi).min(584),
        })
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
        if self.w >= 500 { 24 } else { 14 }
    }
    pub fn tabs(self) -> i32 {
        (self.h / 11).clamp(36, 52)
    }
    pub fn footer(self) -> i32 {
        self.h - (self.h / 9).clamp(46, 64)
    }
    pub fn row(self) -> i32 {
        (self.h / 15).max(28).min(self.h / 13)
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
        let bottom = self.lettering().top - self.gap();
        rect(
            self.margin(),
            bottom - 2 * self.row(),
            self.w - self.margin(),
            bottom,
        )
    }

    pub fn lettering(self) -> RECT {
        let bottom = self.footer() - self.gap();
        rect(
            self.margin(),
            bottom - 4 * self.row(),
            self.w - self.margin(),
            bottom,
        )
    }

    pub fn preview(self) -> RECT {
        let card = self.lettering();
        let gap = self.gap();
        let left = card.left + gap;
        rect(
            left,
            card.top + gap,
            left + (card.right - card.left) / 3,
            card.bottom - gap,
        )
    }

    pub fn search(self) -> RECT {
        let y = self.tabs() + if self.h >= 420 { 16 } else { 8 };
        rect(self.margin() + 136, y, self.w - self.margin(), y + 34)
    }

    pub fn list(self) -> RECT {
        let gap = if self.h >= 420 { 14 } else { 8 };
        rect(
            self.margin(),
            self.search().bottom + gap,
            self.w - self.margin(),
            self.footer() - gap,
        )
    }

    pub fn toolbar_bottom(self) -> i32 {
        self.list().top + if self.h >= 420 { 44 } else { 38 }
    }

    pub fn at(self, id: i32) -> RECT {
        let m = self.margin();
        let end = self.w - m;
        let card = self.options();
        let mid = (self.footer() + self.h) / 2;
        let edit = self.search();
        let list = self.list();
        match id {
            APPEAR => rect(m - 6, 0, m + 78, self.tabs()),
            MENUS => rect(m + 84, 0, m + 198, self.tabs()),
            DAY..=NATIVE | DEFAULT_BG..=GLASS => {
                let bottom = card.top - self.heading();
                let gap = if self.w >= 500 { 10 } else { 6 };
                let (i, count, left, top, bottom) = if id >= DEFAULT_BG {
                    (id - DEFAULT_BG, 4, m + 46, bottom - self.row(), bottom)
                } else {
                    let spacing = self.gap();
                    (
                        id - DAY,
                        3,
                        m,
                        self.tabs() + self.heading(),
                        bottom - self.row() - spacing,
                    )
                };
                let x = |col| left + col * (end - left + gap) / count;
                rect(x(i), top, x(i + 1) - gap, bottom)
            }
            SYSTEM..=LARGE => {
                let x = end - 14;
                let slot = ((end - m - 228) / 3).clamp(36, 52);
                let half = (self.row() / 2 - 3).min(16);
                let y = card.top + self.row() / 2;
                let right = x - (LARGE - id) * (slot + 4);
                let width = if id == SYSTEM { 84 } else { slot };
                rect(right - width, y - half, right, y + half)
            }
            BADGES | CHECKS => {
                let x = self.w / 2;
                let (left, right) = if id == BADGES {
                    (m + 6, x)
                } else {
                    (x + 1, end - 6)
                };
                rect(left, card.top + self.row() + 1, right, card.bottom - 2)
            }
            SHOW_LABELS..=PLATE_TITLE | PLAIN..=DARK => {
                let top = self.lettering().top;
                let left = self.preview().right + if self.w >= 500 { 20 } else { 12 };
                let right = end - 14;
                let field = left + 42;
                if id == SHOW_LABELS {
                    return rect(left - 6, top + 2, end - 6, top + self.row() - 1);
                }
                let row = match id {
                    FAMILY | FAMILY_TITLE => 1,
                    POINTS | POINTS_TITLE => 2,
                    _ => 3,
                };
                let y = top + row * self.row() + self.row() / 2;
                let half = (self.row() / 2 - 2).min(16);
                let (l, r) = match id {
                    FAMILY_TITLE..=PLATE_TITLE => (left, field - 4),
                    FAMILY | POINTS => (field, right),
                    _ => {
                        let edge = |i| field + i * (right - field + 4) / 3;
                        (edge(id - PLAIN), edge(id - PLAIN + 1) - 4)
                    }
                };
                rect(l, y - half, r, y + half)
            }
            SCOPE => rect(m, edit.top, end.min(edit.left - 10), edit.top + 280),
            SEARCH => rect(
                edit.left + 32,
                edit.top + 6,
                edit.right - 8,
                edit.bottom - 4,
            ),
            RESET => rect(m, mid - 17, m + 140, mid + 17),
            NEW_FOLDER..=MORE => {
                let (left, right) = match (self.w >= 460, id) {
                    (true, NEW_FOLDER) => (m + 6, m + 124),
                    (true, GROUP) => (m + 126, m + 232),
                    (true, MOVE) => (end - 170, end - 80),
                    (true, _) => (end - 78, end - 6),
                    (false, NEW_FOLDER) => (m + 6, m + 98),
                    (false, GROUP) => (m + 100, m + 178),
                    (false, MOVE) => (end - 146, end - 70),
                    (false, _) => (end - 68, end - 6),
                };
                let mid = (list.top + self.toolbar_bottom()) / 2;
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
        unsafe {
            let layout = Layout::new(dpi, work)?;
            let mut r = layout.scale(rect(0, 0, layout.w, layout.h));
            AdjustWindowRectExForDpi(&mut r, STYLE, false, EXTRA, dpi).map_err(error)?;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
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
