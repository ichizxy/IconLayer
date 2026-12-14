use super::*;

pub(super) const STYLE: WINDOW_STYLE =
    WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_CLIPCHILDREN.0);
pub(super) const EXTRA: WINDOW_EX_STYLE =
    WINDOW_EX_STYLE(WS_EX_APPWINDOW.0 | WS_EX_DLGMODALFRAME.0);

pub(super) fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub area: RECT,
    pub dpi: i32,
    w: i32,
    h: i32,
}

impl Layout {
    pub fn monitor(dpi: u32, anchor: POINT, suggested: Option<RECT>) -> AppResult<Self> {
        unsafe {
            let monitor = match suggested {
                Some(r) => MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST),
                None => MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST),
            };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok().map_err(error)?;
            Self::on(dpi, info.rcWork, suggested)
        }
    }

    pub fn on(dpi: u32, work: RECT, suggested: Option<RECT>) -> AppResult<Self> {
        let mut r = RECT::default();
        unsafe { AdjustWindowRectExForDpi(&mut r, STYLE, false, EXTRA, dpi) }.map_err(error)?;
        let (fw, fh) = (r.right - r.left, r.bottom - r.top);
        let (x, y) = (work.right - work.left - fw, work.bottom - work.top - fh);
        // Collapse margins and shorten the sidebar before scaling controls.
        let dpi = (dpi as i32).min(x * 96 / 330).min(y * 96 / 302).max(1);
        let mut layout = Self {
            area: RECT::default(),
            dpi,
            w: (x * 96 / dpi).min(524),
            h: (y * 96 / dpi).min(410),
        };
        let w = layout.px(layout.w) + fw;
        let h = layout.px(layout.h) + fh;
        let (left, top) = suggested.map(|r| (r.left, r.top)).unwrap_or((
            (work.left + work.right - w) / 2,
            (work.top + work.bottom - h) / 2,
        ));
        let left = left.clamp(work.left, (work.right - w).max(work.left));
        let top = top.clamp(work.top, (work.bottom - h).max(work.top));
        layout.area = rect(left, top, left + w, top + h);
        Ok(layout)
    }

    pub fn px(self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }

    // A second click at Save / Clean must never confirm removal.
    pub(super) fn control(self, id: i32, prompt: Option<Prompt>, customized: bool) -> RECT {
        if let Some(prompt) = prompt {
            let x = self.w / 2;
            let y = self.h / 2;
            let offset = if matches!(prompt, Prompt::Manual) {
                24
            } else {
                0
            };
            let inset = ((self.w - 342) / 2).max(12);
            let (l, t, r, b) = match id {
                NOTICE => (inset, y - 94 + offset, self.w - inset, y + 40 - offset),
                CONFIRM => (x - 119, y + 46 - offset, x - 5, y + 80 - offset),
                CANCEL => (x + 5, y + 46 - offset, x + 119, y + 80 - offset),
                _ => return self.at(id),
            };
            return rect(self.px(l), self.px(t), self.px(r), self.px(b));
        }
        if id == CLEAN && !customized {
            let mut r = self.at(RESTORE);
            r.right = r.left + self.px(114);
            return r;
        }
        self.at(id)
    }

    pub fn at(self, id: i32) -> RECT {
        let margin = if self.w >= 470 && self.h >= 370 {
            20
        } else {
            12
        };
        let start = self.w - margin - (self.w / 4).max(106);
        let end = self.w - margin;
        let footer = self.h - 34 - margin * 2;
        let bottom = footer - margin;
        let first = (bottom - 140).min(margin + 142);
        let mid = footer + margin;
        let button = ((self.w - 210) / 2).min(self.w / 5).min(92);
        let available = end - 2 * button - 10 - margin;
        let restore = (available - 96).min(102);
        let clean = (available - restore - 14).min(114);
        let (l, t, r, b) = match id {
            STAGE => (margin, margin, start - margin, bottom),
            PREVIEW => (start, margin, end, first - 12),
            SELECT => (start, first, end, first + 34),
            PERCENT => (start, bottom - 96, end, bottom - 72),
            ZOOM => (start, bottom - 72, end, bottom - 44),
            RESET => (start, bottom - 34, end, bottom),
            RESTORE => (margin, mid, margin + restore, mid + 34),
            CLEAN => (
                margin + restore + 6,
                mid,
                margin + restore + 6 + clean,
                mid + 34,
            ),
            NOTICE | CONFIRM => (0, 0, 0, 0),
            SAVE => (end - 2 * button - 10, mid, end - button - 10, mid + 34),
            CANCEL => (end - button, mid, end, mid + 34),
            FOOTER => (0, footer, self.w, self.h),
            _ => (0, 0, self.w, self.h),
        };
        rect(self.px(l), self.px(t), self.px(r), self.px(b))
    }

    // Local to the crop child HWND. Scale first, then make an exact square:
    // independent rounding of the four sides gives an off-by-one at 150%.
    pub fn frame(self) -> RECT {
        let r = self.at(STAGE);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let side = w.min(h) * 4 / 5;
        let (x, y) = ((w - side) / 2, (h - side) / 2);
        rect(x, y, x + side, y + side)
    }
}
