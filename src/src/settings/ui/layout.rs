//! Resolve the monitor and native window. The settings service supplies
//! both the preferred size and the actual client/control projection.
use super::*;

use frame::{EXTRA, STYLE};
pub(super) use theme::rect;

pub(super) fn native(r: ui_core::Rect) -> RECT {
    rect(r.left, r.top, r.right, r.bottom)
}

pub(super) struct Placement {
    pub layout: Layout,
    pub area: RECT,
}

impl Placement {
    pub fn monitor(suggested: Option<(u32, RECT)>) -> AppResult<Self> {
        let (dpi, work) = Self::work_area(suggested)?;
        Self::on(dpi, work, suggested.map(|(_, r)| r))
    }

    pub(super) fn work_area(suggested: Option<(u32, RECT)>) -> AppResult<(u32, RECT)> {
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
            Ok((dpi, info.rcWork))
        }
    }

    pub fn on(dpi: u32, work: RECT, suggested: Option<RECT>) -> AppResult<Self> {
        let layout = Layout::for_work_area(
            dpi,
            work.right - work.left,
            work.bottom - work.top,
            frame::HEADER,
        );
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
