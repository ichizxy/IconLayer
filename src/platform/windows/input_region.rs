use crate::{
    application::{AppResult, box_session::BoxSession},
    ui::box_view::BoxView,
};
use std::{mem::size_of, ptr::null};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

/// Explicit input geometry shared by layered and unredirected input surfaces.
/// The separate visual sibling remains fully click-through.
pub(super) fn update(window: HWND, app: &BoxSession, view: &BoxView) -> AppResult<()> {
    if app.presentation.desktop.is_some() && !app.desktop_grid_active() {
        unsafe {
            let region = CreateRectRgn(
                0,
                0,
                if app.capture_desktop_drop {
                    app.layout.rect.width
                } else {
                    0
                },
                if app.capture_desktop_drop {
                    view.height(app)
                } else {
                    0
                },
            );
            if region.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            if app.capture_desktop_drop {
                for rect in &app.desktop_drop_holes {
                    let item =
                        CreateRectRgn(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
                    if item.is_null() {
                        DeleteObject(region);
                        return Err(std::io::Error::last_os_error().into());
                    }
                    let result = CombineRgn(region, region, item, RGN_DIFF);
                    DeleteObject(item);
                    if result == 0 {
                        DeleteObject(region);
                        return Err(std::io::Error::last_os_error().into());
                    }
                }
            }
            return apply(window, app, view, region);
        }
    }
    let width = app.layout.rect.width;
    let height = view.height(app);
    let mut rectangles = Vec::new();
    let dock = app
        .presentation
        .dock
        .as_ref()
        .map(|_| view.dock_interactive_rects(app));
    for y in 0..height {
        for (left, right) in dock.as_ref().map_or_else(
            || view.interactive_spans(app, y),
            |rects| view.dock_spans(app, y, rects),
        ) {
            rectangles.push(RECT {
                left,
                top: y,
                right,
                bottom: y + 1,
            });
        }
    }
    // RGNDATAHEADER/RECT have 4-byte alignment. Word storage supplies the exact
    // packed Win32 buffer shape, with sorted disjoint one-pixel-high rectangles.
    let bytes = size_of::<RGNDATAHEADER>() + rectangles.len() * size_of::<RECT>();
    let mut buffer = vec![0u32; bytes / size_of::<u32>()];
    unsafe {
        let header = buffer.as_mut_ptr().cast::<RGNDATAHEADER>();
        header.write(RGNDATAHEADER {
            dwSize: size_of::<RGNDATAHEADER>() as u32,
            iType: RDH_RECTANGLES,
            nCount: rectangles.len() as u32,
            nRgnSize: (rectangles.len() * size_of::<RECT>()) as u32,
            rcBound: RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
        });
        std::ptr::copy_nonoverlapping(
            rectangles.as_ptr(),
            header.add(1).cast::<RECT>(),
            rectangles.len(),
        );
        let region = ExtCreateRegion(null(), bytes as u32, header.cast());
        if region.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        apply(window, app, view, region)
    }
}
fn apply(window: HWND, app: &BoxSession, view: &BoxView, region: HRGN) -> AppResult<()> {
    let width = app.layout.rect.width;
    let height = view.height(app);
    unsafe {
        // SetWindowRgn takes ownership only on success; it releases the old region.
        if SetWindowRgn(window, region, 0) == 0 {
            DeleteObject(region);
            return Err(std::io::Error::last_os_error().into());
        }
        let mut position = POINT {
            x: app.layout.rect.x,
            y: app.layout.rect.y,
        };
        if !GetParent(window).is_null() && ScreenToClient(GetParent(window), &mut position) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if SetWindowPos(
            window,
            std::ptr::null_mut(),
            position.x,
            position.y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}
