//! Explorer positions are in list-view coordinates, not screen coordinates.
//! Read the real view on the DPI-aware STA, never a preview's folder view.
use super::Pidl;
use crate::{AppResult, model::Point};
use std::{ffi::OsString, os::windows::ffi::OsStringExt};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, HWND, POINT, S_FALSE},
        System::{Com::*, Variant::VARIANT},
        UI::{
            Accessibility::{AccessibleObjectFromWindow, IAccessible},
            HiDpi::GetDpiForWindow,
            Shell::*,
            WindowsAndMessaging::{FindWindowExW, OBJID_CLIENT},
        },
    },
    core::{Interface, w},
};

pub(crate) struct Layout {
    pub(crate) items: Vec<Position>,
    pub(crate) icon: i32,
    pub(crate) step: Point,
    pub(crate) grid: bool,
    pub(crate) auto: bool,
}

pub(crate) struct Position {
    pub(crate) parsing: OsString,
    /// Upper-left of the image, in physical virtual-screen pixels.
    pub(crate) point: Point,
}

fn error(what: &'static str) -> impl FnOnce(windows::core::Error) -> String {
    move |e| format!("无法读取原生桌面{what} ({:#010X})", e.code().0)
}

fn desktop() -> windows::core::Result<(HWND, IFolderView2)> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let desktop = windows.FindWindowSW(
            &VARIANT::from(CSIDL_DESKTOP as i32),
            &VARIANT::default(),
            SWC_DESKTOP,
            &mut 0,
            SWFO_NEEDDISPATCH,
        )?;
        let services: IServiceProvider = desktop.cast()?;
        let browser: IShellBrowser = services.QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let list = FindWindowExW(Some(view.GetWindow()?), None, w!("SysListView32"), None)?;
        Ok((list, view.cast()?))
    }
}

fn positions(view: &IFolderView2) -> AppResult<Vec<Position>> {
    let mut items = Vec::new();
    unsafe {
        if view.ItemCount(SVGIO_ALLVIEW).map_err(error("项目数"))? == 0 {
            return Ok(items);
        }
        let ids: IEnumIDList = view.Items(SVGIO_ALLVIEW).map_err(error("枚举"))?;
        loop {
            let mut child = [std::ptr::null_mut()];
            let result = ids.Next(&mut child, None);
            if result == S_FALSE {
                break;
            }
            result.ok().map_err(error("下一项"))?;
            // This view's parent is the Shell namespace root. The very same
            // PIDL supplies both identity and position, including virtual items.
            let pidl = Pidl(child[0]);
            let pos = view
                .GetItemPosition(pidl.ptr())
                .map_err(error("图标位置"))?;
            let name = SHGetNameFromIDList(pidl.ptr(), SIGDN_DESKTOPABSOLUTEPARSING)
                .map_err(error("解析名"))?;
            let parsing = OsString::from_wide(name.as_wide());
            CoTaskMemFree(Some(name.0.cast()));
            items.push(Position {
                parsing,
                point: Point { x: pos.x, y: pos.y },
            });
        }
    }
    Ok(items)
}

const CHANGED: &str = "无法确认原生桌面坐标，请在图标排列稳定后重试";

// MSAA provides physical item rectangles even when the list is hidden.
// Read only anonymous geometry. No names, selection, or list-view messages.
fn screen_images(list: HWND, step: Point, icon: i32) -> AppResult<Vec<(i32, i32)>> {
    unsafe {
        let mut ptr = std::ptr::null_mut();
        AccessibleObjectFromWindow(list, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut ptr)
            .map_err(error("列表辅助功能"))?;
        if ptr.is_null() {
            return Err(CHANGED.into());
        }
        let accessible = IAccessible::from_raw(ptr);
        let mut images = Vec::new();
        let count = accessible.accChildCount().map_err(error("元素总数"))?;
        for id in 1..=count {
            let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
            // The list may also advertise a non-item child without a
            // location. Only accept a complete match to the PIDLs below.
            match accessible.accLocation(&mut x, &mut y, &mut w, &mut h, &id.into()) {
                Ok(()) if w >= icon && h >= icon => {}
                Ok(()) => continue,
                Err(e) if e.code() == E_INVALIDARG => continue,
                Err(e) => return Err(error("元素矩形")(e)),
            }
            // SysListView32 centers the image on the slot, with 2 physical
            // pixels above it. The enclosing text rectangle may be wider.
            images.push((x + (step.x - icon) / 2, y + 2));
        }
        Ok(images)
    }
}

// The list's internal origin can differ from ClientToScreen(0,0). Require a
// single translation of the complete point multiset. MSAA child order never
// assigns a position to an item, even for overlapping icons or manual layouts.
fn to_screen(items: &mut [Position], mut images: Vec<(i32, i32)>) -> AppResult<()> {
    let mut points: Vec<_> = items.iter().map(|i| (i.point.x, i.point.y)).collect();
    if points.len() != images.len() {
        return Err(CHANGED.into());
    }
    if points.is_empty() {
        return Ok(());
    }
    points.sort_unstable();
    images.sort_unstable();
    let dx = images[0].0.checked_sub(points[0].0).ok_or(CHANGED)?;
    let dy = images[0].1.checked_sub(points[0].1).ok_or(CHANGED)?;
    for ((x, y), (sx, sy)) in points.into_iter().zip(images) {
        if x.checked_add(dx) != Some(sx) || y.checked_add(dy) != Some(sy) {
            return Err(CHANGED.into());
        }
    }
    for item in items {
        item.point.x += dx;
        item.point.y += dy;
    }
    Ok(())
}

pub(crate) fn read() -> AppResult<Layout> {
    if crate::check::isolated() {
        return Err("隔离视图不可读取桌面布局".into());
    }
    let (list, view) = desktop().map_err(error("视图"))?;
    let mut mode = FOLDERVIEWMODE::default();
    let mut size = 0;
    let mut spacing = POINT::default();
    let (dpi, flags) = unsafe {
        view.GetViewModeAndIconSize(&mut mode, &mut size)
            .map_err(error("图标大小"))?;
        view.GetSpacing(&mut spacing).map_err(error("图标间距"))?;
        (
            GetDpiForWindow(list),
            view.GetCurrentFolderFlags().map_err(error("排列方式"))?,
        )
    };
    // Explorer reports its zoom at 96 DPI, but spacing and positions are
    // already physical. Scale once, at the list's DPI, even across monitors.
    let icon = i32::try_from((i64::from(size) * i64::from(dpi) + 48) / 96).map_err(|_| CHANGED)?;
    let step = Point {
        x: spacing.x,
        y: spacing.y,
    };
    if mode != FVM_ICON || icon <= 0 || step.x < icon || step.y < icon {
        return Err("原生桌面不是可识别的图标视图".into());
    }
    let mut items = positions(&view)?;
    to_screen(&mut items, screen_images(list, step, icon)?)?;
    Ok(Layout {
        items,
        icon,
        step,
        grid: flags & FWF_SNAPTOGRID.0 as u32 != 0,
        auto: flags & FWF_AUTOARRANGE.0 as u32 != 0,
    })
}

#[test]
fn anonymous_geometry_only_translates_the_view() {
    let mut items = [
        Position {
            parsing: "A".into(),
            point: Point { x: 2048, y: 33 },
        },
        Position {
            parsing: "B".into(),
            point: Point { x: 71, y: 247 },
        },
        Position {
            parsing: "C".into(),
            point: Point { x: 71, y: 247 },
        },
    ];
    to_screen(&mut items, vec![(-1849, 252), (128, 38), (-1849, 252)]).unwrap();
    assert_eq!(items[0].point, Point { x: 128, y: 38 });
    assert_eq!(items[1].point, Point { x: -1849, y: 252 });
    assert_eq!(items[1].point, items[2].point);
    assert!(to_screen(&mut items, vec![(-1849, 252), (128, 38)]).is_err());
    assert!(to_screen(&mut items, vec![(-1849, 252), (128, 38), (-1849, 251)]).is_err());
}

#[test]
#[ignore = "read-only live Explorer geometry, explicit opt-in only"]
fn inspect_live_layout() {
    use std::{collections::HashSet, path::Path};
    use windows::Win32::UI::{HiDpi::*, WindowsAndMessaging::IsWindowVisible};
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }.unwrap();
    let _com = super::Apartment::enter().unwrap();
    let started = std::time::Instant::now();
    let layout = read().unwrap();
    let elapsed = started.elapsed();
    let (list, view) = desktop().unwrap();
    let n = layout.items.len();
    assert_eq!(
        n,
        unsafe { view.ItemCount(SVGIO_ALLVIEW) }.unwrap() as usize
    );
    let ids: HashSet<_> = layout.items.iter().map(|p| &p.parsing).collect();
    assert_eq!(ids.len(), n);
    let from_root = |public| {
        let root = super::desktop_directory(public).unwrap();
        ids.iter()
            .filter(|p| Path::new(p).parent() == Some(Path::new(&root)))
            .count()
    };
    let virtuals = ids.iter().filter(|p| !Path::new(p).is_absolute()).count();
    let mut points: Vec<_> = layout
        .items
        .iter()
        .map(|p| (p.point.x, p.point.y))
        .collect();
    points.sort_unstable();
    println!(
        "count={n} private={} public={} virtual={virtuals} elapsed={elapsed:?}",
        from_root(false),
        from_root(true)
    );
    println!(
        "dpi={} visible={} step={:?} icon={} grid={} auto={} first={:?} last={:?}",
        unsafe { GetDpiForWindow(list) },
        unsafe { IsWindowVisible(list).as_bool() },
        layout.step,
        layout.icon,
        layout.grid,
        layout.auto,
        points.first(),
        points.last()
    );
}
