//! Map client coordinates (preview) or virtual desktop coordinates (layer)
//! to the same physical-pixel work areas.
use crate::{
    AppResult, Item,
    model::{Desktop, Rect, ReflowError},
    text::{self, LabelFont},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Gdi::*,
    UI::{
        HiDpi::*,
        WindowsAndMessaging::{
            EDD_GET_DEVICE_INTERFACE_NAME, GetClientRect, GetSystemMetrics, GetWindowRect,
            MONITORINFOF_PRIMARY, SM_CMONITORS, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
            SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        },
    },
};
use windows::core::{BOOL, PCWSTR};

pub use desktop_core::screens::Monitor;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub bounds: Rect,
    pub monitors: Vec<Monitor>,
}

fn rect(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn monitor_info(h: HMONITOR) -> Option<MONITORINFOEXW> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    unsafe { GetMonitorInfoW(h, &mut info.monitorInfo) }
        .as_bool()
        .then_some(info)
}

// One layered bitmap spans the desktop. Follow its fastest output rather
// than the primary; a preview only pays for displays it actually touches.
// Refresh is not part of Layout identity: a mode change needn't reflow icons.
pub(crate) fn animation_hz(hwnd: HWND) -> u32 {
    unsafe extern "system" fn visit(h: HMONITOR, _: HDC, _: *mut RECT, param: LPARAM) -> BOOL {
        let Some(info) = monitor_info(h) else {
            return true.into();
        };
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // Zero and one mean the driver's default, not a measured rate.
        if unsafe {
            EnumDisplaySettingsW(
                PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut mode,
            )
        }
        .as_bool()
            && mode.dmFields.contains(DM_DISPLAYFREQUENCY)
            && mode.dmDisplayFrequency > 1
        {
            let fastest = unsafe { &mut *(param.0 as *mut u32) };
            *fastest = (*fastest).max(mode.dmDisplayFrequency);
        }
        true.into()
    }

    let mut bounds = RECT::default();
    let mut fastest = 0u32;
    unsafe {
        if GetWindowRect(hwnd, &mut bounds).is_ok() {
            let _ = EnumDisplayMonitors(
                None,
                Some(&bounds),
                Some(visit),
                LPARAM((&raw mut fastest) as isize),
            );
        }
    }
    ui_core::budget::DESKTOP.animation_hz(fastest)
}

// A GDI display number can move to another panel after hotplug.
// A cloned source, missing interface, or duplicate path has no durable owner.
fn monitor_path(device: &[u16]) -> Option<String> {
    let mut found = None;
    for index in 0.. {
        let mut child = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if !unsafe {
            EnumDisplayDevicesW(
                PCWSTR(device.as_ptr()),
                index,
                &mut child,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
        }
        .as_bool()
        {
            break;
        }
        if !child.StateFlags.contains(DISPLAY_DEVICE_ACTIVE) {
            continue;
        }
        let n = child.DeviceID.iter().position(|&c| c == 0)?;
        if found.is_some() || n == 0 {
            return None;
        }
        found = Some(
            String::from_utf16(&child.DeviceID[..n])
                .ok()?
                .to_ascii_lowercase(),
        );
    }
    found
}

fn distinguish(monitors: &mut [Monitor]) {
    let mut counts = std::collections::HashMap::new();
    for m in monitors.iter() {
        *counts.entry(m.id.clone()).or_insert(0) += 1;
    }
    for (i, m) in monitors.iter_mut().enumerate() {
        if counts[&m.id] != 1 {
            m.id = format!("transient:{i}:{}", m.id);
        }
    }
}

#[test]
fn ambiguous_monitors_are_distinct_and_never_persisted() {
    let mut panels = ["same", "unique", "same"].map(|id| Monitor {
        id: id.into(),
        work: Rect::default(),
        dpi: 96,
    });
    distinguish(&mut panels);
    assert_eq!(panels[1].id, "unique");
    for i in [0, 2] {
        assert!(panels[i].id.starts_with("transient:"));
    }
    assert_ne!(panels[0].id, panels[2].id);
}

impl Layout {
    // Keep rcWork for placement, but identify modes by rcMonitor: moving
    // the taskbar does not change the panel resolution. Match each work
    // area before trusting a second query during a display transition.
    pub(crate) fn display_bounds(&self) -> Vec<Rect> {
        self.matched_display_bounds()
            .unwrap_or_else(|| self.monitors.iter().map(|m| m.work).collect())
    }

    pub(crate) fn matched_display_bounds(&self) -> Option<Vec<Rect>> {
        if self.monitors.len() == 1 {
            return Some(vec![self.bounds]);
        }
        self.monitors
            .iter()
            .map(|monitor| {
                let work = monitor.work;
                let area = RECT {
                    left: work.left,
                    top: work.top,
                    right: work.right,
                    bottom: work.bottom,
                };
                monitor_info(unsafe { MonitorFromRect(&area, MONITOR_DEFAULTTONULL) })
                    .filter(|info| rect(info.monitorInfo.rcWork) == work)
                    .map(|info| rect(info.monitorInfo.rcMonitor))
            })
            .collect()
    }

    pub fn preview(hwnd: HWND) -> AppResult<Self> {
        if crate::session::isolated()
            && let Some(layout) = crate::check::capacity::preview()
        {
            return Ok(layout);
        }
        unsafe {
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r).map_err(|e| e.to_string())?;
            let bounds = rect(r);
            Ok(Self {
                bounds,
                monitors: vec![Monitor {
                    id: "preview".into(),
                    work: bounds,
                    dpi: GetDpiForWindow(hwnd),
                }],
            })
        }
    }

    pub fn physical() -> AppResult<Self> {
        Self::enumerate::<true>()
    }

    // The guard only needs to detect a geometry or DPI change. Never
    // enumerate device interfaces in the recovery process.
    pub(crate) fn geometry() -> Option<Self> {
        Self::enumerate::<false>().ok()
    }

    fn enumerate<const PATHS: bool>() -> AppResult<Self> {
        unsafe extern "system" fn visit<const PATHS: bool>(
            h: HMONITOR,
            _: HDC,
            _: *mut RECT,
            param: LPARAM,
        ) -> BOOL {
            let layout = unsafe { &mut *(param.0 as *mut Layout) };
            let Some(info) = monitor_info(h) else {
                return false.into();
            };
            let (mut dx, mut dy) = (0, 0);
            let screen = info.monitorInfo.rcMonitor;
            let work = info.monitorInfo.rcWork;
            if unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }.is_err()
                || !(12..=1920).contains(&dx)
                || !(12..=1920).contains(&dy)
                || work.left >= work.right
                || work.top >= work.bottom
                || work.left < screen.left
                || work.top < screen.top
                || work.right > screen.right
                || work.bottom > screen.bottom
            {
                return false.into();
            }
            let end = info
                .szDevice
                .iter()
                .position(|&ch| ch == 0)
                .unwrap_or(info.szDevice.len());
            let path = if PATHS {
                monitor_path(&info.szDevice)
            } else {
                None
            };
            let monitor = Monitor {
                id: path.unwrap_or_else(|| {
                    format!(
                        "transient:{}",
                        String::from_utf16_lossy(&info.szDevice[..end])
                    )
                }),
                work: rect(info.monitorInfo.rcWork),
                dpi: dx,
            };
            if info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0 {
                layout.monitors.insert(0, monitor);
            } else {
                layout.monitors.push(monitor);
            }
            let r = info.monitorInfo.rcMonitor;
            layout.bounds.left = layout.bounds.left.min(r.left);
            layout.bounds.top = layout.bounds.top.min(r.top);
            layout.bounds.right = layout.bounds.right.max(r.right);
            layout.bounds.bottom = layout.bounds.bottom.max(r.bottom);
            true.into()
        }
        let mut layout = Self {
            bounds: Rect::default(),
            monitors: vec![],
        };
        unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(visit::<PATHS>),
                LPARAM((&raw mut layout) as isize),
            )
        }
        .ok()
        .map_err(|e| format!("无法枚举显示器: {e}"))?;
        if layout.monitors.is_empty() {
            return Err("没有可用显示器".into());
        }
        // A mode switch can straddle the enumeration. Do not reflow a
        // partial topology (in particular, do not infer a capacity failure).
        let r = layout.bounds;
        if unsafe {
            // Mirroring drivers may enumerate extra pseudo-monitors.
            (layout.monitors.len() as i32) < GetSystemMetrics(SM_CMONITORS)
                || r.left != GetSystemMetrics(SM_XVIRTUALSCREEN)
                || r.top != GetSystemMetrics(SM_YVIRTUALSCREEN)
                || r.right - r.left != GetSystemMetrics(SM_CXVIRTUALSCREEN)
                || r.bottom - r.top != GetSystemMetrics(SM_CYVIRTUALSCREEN)
        } {
            return Err("显示器布局尚未就绪".into());
        }
        if PATHS {
            distinguish(&mut layout.monitors);
        }
        Ok(layout)
    }

    pub(crate) fn apply_labels(
        &self,
        items: &[Item],
        desktop: &mut Desktop,
        font: &LabelFont,
        visible: bool,
    ) -> AppResult<()> {
        // Use the effective DPI of the current grids, not the nominal DPI
        // of a monitor which may be running a compressed preview.
        let width = desktop.native_title_width();
        desktop.set_labels(font, visible, |dpi| {
            text::measure_labels(items, dpi, font, width)
        })
    }

    pub(crate) fn refresh_labels(&self, items: &[Item], desktop: &mut Desktop) -> AppResult<()> {
        let width = desktop.native_title_width();
        let font = desktop.label_font().clone();
        desktop.refresh_labels(|dpi| text::measure_labels(items, dpi, &font, width))
    }

    pub fn reflow(
        &self,
        items: &[Item],
        checkboxes: bool,
        desktop: &mut Desktop,
    ) -> Result<(), ReflowError> {
        desktop.reflow_monitors(
            &self.monitors,
            items.len(),
            checkboxes,
            |dpi, font, width| text::measure_labels(items, dpi, font, width),
        )
    }
}
