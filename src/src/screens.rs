//! Map client coordinates (preview) or virtual desktop coordinates (layer)
//! to the same physical-pixel work areas.
use crate::{
    AppResult, Item,
    model::{Desktop, Rect, ReflowError, Screen},
    text::{self, LabelFont},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Gdi::*,
    UI::{
        HiDpi::*,
        WindowsAndMessaging::{
            EDD_GET_DEVICE_INTERFACE_NAME, GetClientRect, GetWindowRect, MONITORINFOF_PRIMARY,
        },
    },
};
use windows::core::{BOOL, PCWSTR};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    pub id: String,
    pub work: Rect,
    pub dpi: u32,
}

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
    // Bound the work a driver can request, even on virtual displays.
    if fastest == 0 {
        60
    } else {
        fastest.clamp(24, 480)
    }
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
    pub fn preview(hwnd: HWND) -> AppResult<Self> {
        if crate::check::isolated()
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
        unsafe extern "system" fn visit(h: HMONITOR, _: HDC, _: *mut RECT, param: LPARAM) -> BOOL {
            let layout = unsafe { &mut *(param.0 as *mut Layout) };
            let Some(info) = monitor_info(h) else {
                return false.into();
            };
            let (mut dx, mut dy) = (0, 0);
            if unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }.is_err() {
                return false.into();
            }
            let end = info
                .szDevice
                .iter()
                .position(|&ch| ch == 0)
                .unwrap_or(info.szDevice.len());
            let monitor = Monitor {
                id: monitor_path(&info.szDevice).unwrap_or_else(|| {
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
        unsafe { EnumDisplayMonitors(None, None, Some(visit), LPARAM((&raw mut layout) as isize)) }
            .ok()
            .map_err(|e| format!("无法枚举显示器: {e}"))?;
        if layout.monitors.is_empty() {
            return Err("没有可用显示器".into());
        }
        distinguish(&mut layout.monitors);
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
        // Native images can share a label area or straddle canonical slots.
        // Only the model knows whether the unpositioned subset fits. Scaling
        // down to a generic capacity estimate would silently alter their pixels.
        let title_width = desktop.native_title_width();
        let native = title_width.is_some();
        // Keep the natural scale whenever possible. A removed screen can leave
        // too few cells: shrink in tandem, remeasuring rather than clipping.
        // Above 360 physical DPI even the tenth-size grid can exceed the
        // minimum. Always test the real floor, but measure it only once.
        for percent in (0..=10).rev() {
            let scale = |m: &Monitor| {
                if native {
                    m.dpi
                } else {
                    ((m.dpi * percent + 5) / 10).max(36)
                }
            };
            let minimum = native || self.monitors.iter().all(|m| scale(m) == 36);
            let size = desktop.view().size;
            if !minimum
                && self
                    .monitors
                    .iter()
                    .map(|m| size.capacity_ceiling(m.work, scale(m)))
                    .sum::<usize>()
                    < items.len()
            {
                continue;
            }
            let mut screens: Vec<Screen> = Vec::new();
            let mut titles = std::collections::BTreeMap::new();
            let mut slot_heights = std::collections::BTreeMap::new();
            for m in &self.monitors {
                let dpi = scale(m);
                let mut screen = if let Some(previous) = screens.iter().find(|s| s.dpi == dpi) {
                    // Font, line breaks and checkbox metrics are per DPI;
                    // physical identity and work area belong to each panel.
                    let mut copy = previous.clone();
                    copy.id.clone_from(&m.id);
                    copy.work = m.work;
                    copy
                } else {
                    let font = desktop.label_font();
                    if !native && *font != LabelFont::default() {
                        // The generated grid reserves the same compact slot
                        // as before customization, including at the last row.
                        let base = text::measure(items, m.id.clone(), m.work, dpi, checkboxes)?;
                        slot_heights.insert(dpi, base.compact_height());
                    }
                    let measured = text::measure_labels(items, dpi, font, title_width)?;
                    titles.insert(dpi, measured.titles);
                    Screen {
                        id: m.id.clone(),
                        work: m.work,
                        dpi,
                        physical_dpi: m.dpi,
                        checkboxes,
                        labels: measured.labels,
                        line_px: measured.line_px,
                    }
                };
                screen.physical_dpi = m.dpi;
                screens.push(screen);
            }
            match desktop.reflow_measured(screens, &titles, &slot_heights) {
                Ok(()) => return Ok(()),
                Err(ReflowError::Capacity { .. }) if !minimum => continue,
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }
}
