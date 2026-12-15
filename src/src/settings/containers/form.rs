//! Monitor selection and native host for the shared shelf form.
use super::*;
use frame::{EXTRA, STYLE};

// Enter and Escape route through the IDs reserved by the native dialog.
const _: () = assert!(SAVE == IDOK.0 && CANCEL == IDCANCEL.0);

pub(super) fn native(r: ui_core::Rect) -> RECT {
    rect(r.left, r.top, r.right, r.bottom)
}

pub(super) struct Position {
    pub scale: Metrics,
    pub window: RECT,
}

impl Position {
    pub fn monitor(design: Design, at: POINT, suggested: Option<(u32, RECT)>) -> AppResult<Self> {
        unsafe {
            let (dpi, monitor) = match suggested {
                Some((dpi, r)) => (dpi, MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST)),
                None => {
                    let m = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
                    let (mut dpi, mut y) = (0, 0);
                    GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut y).map_err(error)?;
                    (dpi, m)
                }
            };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok().map_err(error)?;
            Self::on(design, dpi, info.rcWork, at, suggested.map(|(_, r)| r))
        }
    }

    pub fn on(
        design: Design,
        dpi: u32,
        work: RECT,
        at: POINT,
        suggested: Option<RECT>,
    ) -> AppResult<Self> {
        let width = work.right - work.left;
        let height = work.bottom - work.top;
        let scale = Metrics::fit(design, dpi as i32, width, height, frame::HEADER);
        let w = scale.px(scale.w);
        let h = scale.px(scale.h);
        // Prefer a side clear of the point that opened the panel for live previews.
        let gap = scale.px(24);
        let (x, y) = suggested.map(|r| (r.left, r.top)).unwrap_or_else(|| {
            let x = if work.right - at.x >= at.x - work.left {
                at.x + gap
            } else {
                at.x - w - gap
            };
            (x, at.y - h / 2)
        });
        let x = x.clamp(work.left, (work.right - w).max(work.left));
        let y = y.clamp(work.top, (work.bottom - h).max(work.top));
        Ok(Self {
            scale,
            window: rect(x, y, x + w, y + h),
        })
    }

    pub fn create(&self, owner: HWND) -> AppResult<HWND> {
        unsafe {
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(None).map_err(error)?.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(error)?,
                lpszClassName: w!("RustIconLayer.ContainerSettings"),
                lpfnWndProc: Some(dialog_proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(error(windows::core::Error::from_thread()));
            }
            let r = self.window;
            CreateWindowExW(
                EXTRA,
                class.lpszClassName,
                w!("收纳盒设置"),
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
