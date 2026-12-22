//! Explorer positions are in list-view coordinates, not screen coordinates.
//! Read the real view on the DPI-aware STA, never a preview's folder view.
use super::Pidl;
use crate::{AppResult, model::Point};
use std::{collections::HashMap, ffi::OsString, os::windows::ffi::OsStringExt};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, HWND, POINT, S_FALSE, S_OK},
        System::Com::*,
        UI::{
            Accessibility::{AccessibleObjectFromWindow, IAccessible},
            HiDpi::GetDpiForWindow,
            Shell::*,
            WindowsAndMessaging::{FindWindowExW, OBJID_CLIENT},
        },
    },
    core::{HRESULT, Interface, w},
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
        let view = super::desktop_view()?;
        let list = FindWindowExW(Some(view.GetWindow()?), None, w!("SysListView32"), None)?;
        Ok((list, view.cast()?))
    }
}

fn has_next(hr: HRESULT, present: bool, remaining: usize) -> AppResult<bool> {
    match hr {
        S_OK if present && remaining > 0 => Ok(true),
        S_FALSE if !present && remaining == 0 => Ok(false),
        S_OK | S_FALSE => Err(CHANGED.into()),
        _ => Err(format!("无法读取原生桌面下一项 ({:#010X})", hr.0)),
    }
}

fn positions(view: &IFolderView2) -> AppResult<Vec<Position>> {
    let mut items = Vec::new();
    unsafe {
        let count = || view.ItemCount(SVGIO_ALLVIEW).map_err(error("项目数"));
        let expected = count()?;
        let limit = usize::try_from(expected).map_err(|_| CHANGED)?;
        if expected == 0 {
            return complete(items, expected, count()?);
        }
        let ids: IEnumIDList = view.Items(SVGIO_ALLVIEW).map_err(error("枚举"))?;
        loop {
            let mut child = [std::ptr::null_mut()];
            let result = ids.Next(&mut child, None);
            // Own any allocation before checking even a failing HRESULT.
            let pidl = Pidl(child[0]);
            if !has_next(result, !pidl.ptr().is_null(), limit - items.len())? {
                break;
            }
            // This view's parent is the Shell namespace root. The very same
            // PIDL supplies both identity and position, including virtual items.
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
        complete(items, expected, count()?)
    }
}

const CHANGED: &str = "无法确认原生桌面坐标，请在图标排列稳定后重试";

fn complete(items: Vec<Position>, expected: i32, actual: i32) -> AppResult<Vec<Position>> {
    if expected != actual || usize::try_from(expected) != Ok(items.len()) {
        return Err(CHANGED.into());
    }
    Ok(items)
}

// An unchanged point multiset can hide replacements and swaps. Match each
// parsing name exactly once on both sides of the anonymous MSAA read.
fn stable_positions(before: &[Position], after: &[Position]) -> AppResult<()> {
    let mut remaining: HashMap<_, _> = before.iter().map(|p| (&p.parsing, &p.point)).collect();
    if remaining.len() != before.len() || after.len() != before.len() {
        return Err(CHANGED.into());
    }
    for p in after {
        if p.parsing.is_empty() || remaining.remove(&p.parsing) != Some(&p.point) {
            return Err(CHANGED.into());
        }
    }
    Ok(())
}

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
            images.push((
                x.checked_add((step.x - icon) / 2).ok_or(CHANGED)?,
                y.checked_add(2).ok_or(CHANGED)?,
            ));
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct Metrics {
    list: HWND,
    dpi: u32,
    zoom: i32,
    icon: i32,
    step: Point,
    flags: u32,
}

fn metrics(list: HWND, view: &IFolderView2) -> AppResult<Metrics> {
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
    if mode != FVM_ICON {
        return Err("原生桌面不是可识别的图标视图".into());
    }
    if dpi == 0 || icon <= 0 || step.x < icon || step.y < icon {
        return Err(CHANGED.into());
    }
    Ok(Metrics {
        list,
        dpi,
        zoom: size,
        icon,
        step,
        flags: flags & (FWF_SNAPTOGRID.0 | FWF_AUTOARRANGE.0) as u32,
    })
}

fn verify(
    before: Metrics,
    after: Metrics,
    mut images: Vec<(i32, i32)>,
    mut repeated: Vec<(i32, i32)>,
) -> AppResult<Vec<(i32, i32)>> {
    // A taskbar or DPI change can translate the entire list while leaving
    // all PIDL positions in its local coordinate space exactly unchanged.
    images.sort_unstable();
    repeated.sort_unstable();
    if before != after || images != repeated {
        return Err(CHANGED.into());
    }
    Ok(images)
}

fn sample() -> AppResult<Layout> {
    let (list, view) = desktop().map_err(error("视图"))?;
    let before = metrics(list, &view)?;
    let Metrics {
        step, icon, flags, ..
    } = before;
    let mut items = positions(&view)?;
    let images = screen_images(list, step, icon)?;
    let (list, view) = desktop().map_err(error("视图"))?;
    stable_positions(&items, &positions(&view)?)?;
    let repeated = screen_images(list, step, icon)?;
    let images = verify(before, metrics(list, &view)?, images, repeated)?;
    to_screen(&mut items, images)?;
    Ok(Layout {
        items,
        icon,
        step,
        grid: flags & FWF_SNAPTOGRID.0 as u32 != 0,
        auto: flags & FWF_AUTOARRANGE.0 as u32 != 0,
    })
}

// Never combine good parts of different attempts or retry a COM error.
fn stable_read<T>(mut sample: impl FnMut() -> AppResult<T>) -> AppResult<T> {
    for _ in 0..2 {
        match sample() {
            Err(e) if e == CHANGED => continue,
            result => return result,
        }
    }
    sample()
}

pub(crate) fn read() -> AppResult<Layout> {
    if crate::session::isolated() {
        return Err("隔离视图不可读取桌面布局".into());
    }
    stable_read(sample)
}

#[test]
fn whole_view_retries_only_transient_drift_and_never_mixes_attempts() {
    let base = Metrics {
        list: HWND::default(),
        dpi: 144,
        zoom: 49,
        icon: 74,
        step: Point { x: 115, y: 150 },
        flags: 0,
    };
    let images = vec![(50, 10), (-1000, 7)];
    let reordered = vec![(-1000, 7), (50, 10)];
    for changed in [
        Metrics { dpi: 145, ..base },
        Metrics { zoom: 50, ..base },
        Metrics {
            step: Point { x: 116, y: 150 },
            ..base
        },
        Metrics {
            flags: FWF_SNAPTOGRID.0 as u32,
            ..base
        },
        Metrics {
            flags: FWF_AUTOARRANGE.0 as u32,
            ..base
        },
    ] {
        let mut calls = 0;
        let positions = stable_read(|| {
            calls += 1;
            match calls {
                1 => verify(base, changed, images.clone(), images.clone()),
                2 => verify(base, base, images.clone(), vec![(51, 10), (-999, 7)]),
                _ => verify(base, base, images.clone(), reordered.clone()),
            }
        });
        assert_eq!(calls, 3);
        assert_eq!(positions.as_ref().unwrap(), &reordered);
    }
    for (error, expected) in [(CHANGED, 3), ("COM error", 1)] {
        let mut calls = 0;
        assert_eq!(
            stable_read::<()>(|| {
                calls += 1;
                Err(error.into())
            }),
            Err(error.into())
        );
        assert_eq!(calls, expected);
    }
}

#[test]
fn next_requires_exact_status_pointer_and_count() {
    assert_eq!(has_next(S_OK, true, 1), Ok(true));
    assert_eq!(has_next(S_FALSE, false, 0), Ok(false));
    assert!(has_next(S_OK, false, 1).is_err());
    assert!(has_next(S_OK, true, 0).is_err());
    assert!(has_next(S_FALSE, true, 0).is_err());
    assert!(has_next(S_FALSE, false, 1).is_err());
    for present in [false, true] {
        for hr in [HRESULT(2), E_INVALIDARG] {
            let err = has_next(hr, present, 1).unwrap_err();
            assert!(err.contains(&format!("{:#010X}", hr.0)));
        }
    }
}

#[test]
fn stable_view_requires_complete_unique_bindings() {
    let item = |key: &str, x| Position {
        parsing: key.into(),
        point: Point { x, y: 10 },
    };
    let original = || vec![item("A", 1), item("B", 2), item("C", 2)];
    let before = original();
    let mut reordered = original();
    reordered.reverse();
    stable_positions(&before, &reordered).unwrap();
    stable_positions(&[], &[]).unwrap();

    for mut changed in [
        [item("A", 2), item("B", 1), item("C", 2)],
        [item("A", 1), item("B", 2), item("D", 2)],
        [item("A", 1), item("B", 2), item("B", 2)],
    ] {
        // Geometry alone accepts both snapshots for exactly the same images.
        let images = vec![(102, 20), (101, 20), (102, 20)];
        to_screen(&mut original(), images.clone()).unwrap();
        stable_positions(&before, &changed).unwrap_err();
        stable_positions(&changed, &before).unwrap_err();
        to_screen(&mut changed, images).unwrap();
    }
    stable_positions(&before, &before[..2]).unwrap_err();
    assert!(complete(original(), 4, 4).is_err());
    assert!(complete(original(), 3, 4).is_err());
    assert!(complete(Vec::new(), 0, 1).is_err());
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
