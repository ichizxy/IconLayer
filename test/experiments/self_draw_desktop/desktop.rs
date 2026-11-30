//! The native desktop is queried, never parented, modified, or painted into.
use crate::{
    Result,
    input::{Grid, Limits, Point, Rect},
};
use std::collections::BTreeMap;
use windows::{
    Win32::{
        Foundation::{COLORREF, GENERIC_READ, HWND, LPARAM, POINT, RECT, SIZE, WPARAM},
        Graphics::{Gdi::*, Imaging::*},
        System::{Com::*, Variant::VARIANT},
        UI::{
            Controls::{
                LVM_GETEXTENDEDLISTVIEWSTYLE, LVM_GETITEMSPACING, LVM_GETTEXTCOLOR,
                LVS_EX_CHECKBOXES, LVS_EX_TRANSPARENTSHADOWTEXT,
            },
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCWSTR, PWSTR, w},
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi,
};

pub(crate) struct NativeView {
    list: HWND,
    folder: IFolderView2,
}

impl NativeView {
    pub fn connect() -> Result<Self> {
        unsafe {
            let windows: IShellWindows =
                CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
            let empty = VARIANT::default();
            let dispatch =
                windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut 0, SWFO_NEEDDISPATCH)?;
            let provider: IServiceProvider = dispatch.cast()?;
            let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
            let view = browser.QueryActiveShellView()?;
            let defview = view.GetWindow()?;
            let list = FindWindowExW(Some(defview), None, w!("SysListView32"), None)?;
            let mut shell_pid = 0;
            let mut list_pid = 0;
            GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell_pid));
            GetWindowThreadProcessId(list, Some(&mut list_pid));
            if shell_pid == 0 || shell_pid != list_pid || list_pid == std::process::id() {
                return Err("当前视图不是 Explorer 桌面".into());
            }
            let folder = view.cast()?;
            Ok(Self { list, folder })
        }
    }

    pub fn profile(&self, area: Area, dpi: u32) -> Result<Profile> {
        unsafe {
            let mut native_mode = FOLDERVIEWMODE::default();
            let mut icon = 0;
            self.folder
                .GetViewModeAndIconSize(&mut native_mode, &mut icon)?;
            let mut spacing = POINT::default();
            let mut packed = 0;
            SendMessageTimeoutW(
                self.list,
                LVM_GETITEMSPACING,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                300,
                Some(&mut packed),
            );
            if packed & 0xffff != 0 && (packed >> 16) & 0xffff != 0 {
                spacing = POINT {
                    x: (packed & 0xffff) as i32,
                    y: ((packed >> 16) & 0xffff) as i32,
                };
            } else {
                self.folder.GetSpacing(&mut spacing)?;
            }
            let native_dpi = GetDpiForWindow(self.list.0).max(1);
            let physical = |n: i32| {
                n.signum()
                    * ((i64::from(n).abs() * i64::from(dpi) + i64::from(native_dpi / 2))
                        / i64::from(native_dpi)) as i32
            };
            let icon = ((icon * dpi as i32 + 48) / 96).clamp(8, 512);
            let step = Point {
                x: physical(spacing.x),
                y: physical(spacing.y),
            };
            if step.x < icon || step.y < icon {
                return Err(format!("原生桌面间距无效：{}×{}，图标 {icon}", step.x, step.y).into());
            }
            let mut origin = POINT::default();
            if !ClientToScreen(self.list, &mut origin).as_bool() {
                return Err(windows::core::Error::from_thread().into());
            }
            let px = |n: i32| ((n * dpi as i32) + 48) / 96;
            let inset = Point {
                x: (step.x - icon) / 2,
                y: px(3),
            };
            let (mut offsets_x, mut offsets_y) = (BTreeMap::new(), BTreeMap::new());
            for index in 0..self.folder.ItemCount(SVGIO_ALLVIEW)?.min(256) {
                let item = Pidl(self.folder.Item(index)?);
                let p = self.folder.GetItemPosition(item.0)?;
                let x = p.x + origin.x - area.work.left;
                let y = p.y + origin.y - area.work.top;
                if x < 0
                    || x >= area.work.right - area.work.left
                    || y < 0
                    || y >= area.work.bottom - area.work.top
                {
                    continue;
                }
                *offsets_x
                    .entry((x - inset.x).rem_euclid(step.x))
                    .or_insert(0) += 1;
                *offsets_y.entry(y.rem_euclid(step.y)).or_insert(0) += 1;
            }
            let offset = |samples: &BTreeMap<i32, i32>, step: i32| {
                let v = samples
                    .iter()
                    .max_by_key(|&(_, n)| n)
                    .map_or(0, |(&v, _)| v);
                // A small negative margin is no margin: keep the first hit cell
                // in the work area instead of skipping an entire slot.
                if v >= step - px(8) { 0 } else { v }
            };
            let mut flags = SHELLFLAGSTATE::default();
            SHGetSettings(&mut flags, SSF_DOUBLECLICKINWEBVIEW.0);
            let single_click = flags._bitfield & (1 << 5) == 0;
            let mut font_handle = 0usize;
            let mut font = LOGFONTW::default();
            SendMessageTimeoutW(
                self.list,
                WM_GETFONT,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                300,
                Some(&mut font_handle),
            );
            if font_handle != 0 {
                GetObjectW(
                    HGDIOBJ(font_handle as *mut _),
                    std::mem::size_of::<LOGFONTW>() as i32,
                    Some((&mut font as *mut LOGFONTW).cast()),
                );
            }
            if font.lfFaceName[0] == 0 {
                SystemParametersInfoForDpi(
                    SPI_GETICONTITLELOGFONT.0,
                    std::mem::size_of::<LOGFONTW>() as u32,
                    (&mut font as *mut LOGFONTW).cast(),
                    0,
                    dpi,
                );
            } else {
                font.lfHeight = physical(font.lfHeight);
            }
            let mut style = 0;
            let mut text_color = 0x00ff_ffff;
            SendMessageTimeoutW(
                self.list,
                LVM_GETEXTENDEDLISTVIEWSTYLE,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                300,
                Some(&mut style),
            );
            SendMessageTimeoutW(
                self.list,
                LVM_GETTEXTCOLOR,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                300,
                Some(&mut text_color),
            );
            let limits = Limits {
                double_ms: windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime(),
                double_width: GetSystemMetricsForDpi(SM_CXDOUBLECLK.0, dpi),
                double_height: GetSystemMetricsForDpi(SM_CYDOUBLECLK.0, dpi),
                drag_width: GetSystemMetricsForDpi(SM_CXDRAG.0, dpi),
                drag_height: GetSystemMetricsForDpi(SM_CYDRAG.0, dpi),
                single_click,
            };
            Ok(Profile {
                dpi,
                icon,
                inset,
                limits,
                font,
                text_color: COLORREF(text_color as u32),
                text_shadow: style as u32 & LVS_EX_TRANSPARENTSHADOWTEXT != 0,
                checkboxes: style as u32 & LVS_EX_CHECKBOXES != 0,
                grid: Grid {
                    origin: Point {
                        x: offset(&offsets_x, step.x),
                        y: offset(&offsets_y, step.y),
                    },
                    bounds: Rect {
                        left: 0,
                        top: 0,
                        right: area.work.right - area.work.left,
                        bottom: area.work.bottom - area.work.top,
                    },
                    step,
                },
            })
        }
    }
}

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

pub(crate) struct ShellText(pub PWSTR);
impl Drop for ShellText {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.0.cast())) };
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Area {
    pub monitor: RECT,
    pub work: RECT,
}
impl Area {
    pub fn current(window: HWND) -> Result<Self> {
        unsafe {
            let monitor = if window.is_invalid() {
                MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
            } else {
                MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST)
            };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return Err(windows::core::Error::from_thread().into());
            }
            Ok(Self {
                monitor: info.rcMonitor,
                work: info.rcWork,
            })
        }
    }
}

pub(crate) struct Profile {
    pub dpi: u32,
    pub icon: i32,
    pub inset: Point,
    pub grid: Grid,
    pub limits: Limits,
    pub font: LOGFONTW,
    pub text_color: COLORREF,
    pub text_shadow: bool,
    pub checkboxes: bool,
}
impl Profile {
    pub fn px(&self, dip: i32) -> i32 {
        (dip * self.dpi as i32 + 48) / 96
    }
}

pub(crate) struct Raster {
    pub width: u32,
    pub height: u32,
    /// 32bpp premultiplied BGRA; untouched pixels are all zero.
    pub bytes: Vec<u8>,
}

impl Raster {
    pub fn alpha_bounds(&self) -> Option<Rect> {
        let mut result = Rect {
            left: self.width as i32,
            top: self.height as i32,
            right: 0,
            bottom: 0,
        };
        for (index, pixel) in self.bytes.chunks_exact(4).enumerate() {
            if pixel[3] > 0 {
                let x = (index % self.width as usize) as i32;
                let y = (index / self.width as usize) as i32;
                result.left = result.left.min(x);
                result.top = result.top.min(y);
                result.right = result.right.max(x + 1);
                result.bottom = result.bottom.max(y + 1);
            }
        }
        (result.left < result.right).then_some(result)
    }

    pub fn from_wic(
        wic: &IWICImagingFactory,
        source: &IWICBitmapSource,
        size: Option<SIZE>,
    ) -> Result<Self> {
        unsafe {
            let converter = wic.CreateFormatConverter()?;
            converter.Initialize(
                source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.,
                WICBitmapPaletteTypeCustom,
            )?;
            let mut source: IWICBitmapSource = converter.cast()?;
            if let Some(size) = size {
                let scaler = wic.CreateBitmapScaler()?;
                scaler.Initialize(
                    &source,
                    size.cx as u32,
                    size.cy as u32,
                    WICBitmapInterpolationModeFant,
                )?;
                source = scaler.cast()?;
            }
            let (mut width, mut height) = (0, 0);
            source.GetSize(&mut width, &mut height)?;
            if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 67_108_864 {
                return Err("图像超过预览位图尺寸限制".into());
            }
            let mut bytes = vec![0; (width * height * 4) as usize];
            source.CopyPixels(std::ptr::null(), width * 4, &mut bytes)?;
            Ok(Self {
                width,
                height,
                bytes,
            })
        }
    }
}

pub(crate) struct Background {
    pub color: COLORREF,
    pub image: Option<Raster>,
    // Coordinates are client pixels. The monitor's work area crops the image,
    // it does not stretch the wallpaper to exclude the taskbar.
    pub image_area: RECT,
    pub style: DESKTOP_WALLPAPER_POSITION,
}
impl Background {
    pub fn matte() -> Self {
        Self {
            color: COLORREF(0x0040_3020),
            image: None,
            image_area: RECT::default(),
            style: DWPOS_CENTER,
        }
    }
    pub fn read(area: Area, wic: &IWICImagingFactory) -> Result<Self> {
        unsafe {
            let desktop: IDesktopWallpaper =
                CoCreateInstance(&DesktopWallpaper, None, CLSCTX_LOCAL_SERVER)?;
            let style = desktop.GetPosition()?;
            let mut result = Self {
                color: desktop.GetBackgroundColor()?,
                image: None,
                image_area: area.monitor,
                style,
            };
            for index in 0..desktop.GetMonitorDevicePathCount()? {
                let monitor = ShellText(desktop.GetMonitorDevicePathAt(index)?);
                let id = PCWSTR(monitor.0.0);
                let rect = desktop.GetMonitorRECT(id)?;
                if rect == area.monitor {
                    let path = ShellText(desktop.GetWallpaper(id)?);
                    if !path.0.is_null() && !path.0.as_wide().is_empty() {
                        let decoder = wic.CreateDecoderFromFilename(
                            PCWSTR(path.0.0),
                            None,
                            GENERIC_READ,
                            WICDecodeMetadataCacheOnDemand,
                        )?;
                        let frame: IWICBitmapSource = decoder.GetFrame(0)?.cast()?;
                        result.image = Some(Raster::from_wic(wic, &frame, None)?);
                    }
                }
                if style == DWPOS_SPAN && rect.right > rect.left && rect.bottom > rect.top {
                    result.image_area.left = result.image_area.left.min(rect.left);
                    result.image_area.top = result.image_area.top.min(rect.top);
                    result.image_area.right = result.image_area.right.max(rect.right);
                    result.image_area.bottom = result.image_area.bottom.max(rect.bottom);
                }
            }
            result.image_area.left -= area.work.left;
            result.image_area.right -= area.work.left;
            result.image_area.top -= area.work.top;
            result.image_area.bottom -= area.work.top;
            Ok(result)
        }
    }
}
