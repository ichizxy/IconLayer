use super::{access, layout::Panel, paint::Skin};
use crate::{AppResult, pixels::Dib, shell::error};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

pub(super) const CLASS: PCWSTR = w!("RustIconLayer.Menu");

// The HWND can only read its stable view, never re-enter the session model.
struct View {
    dib: Dib,
    tree: Rc<RefCell<access::Tree>>,
    cancelled: Cell<bool>,
    failed: Cell<bool>,
}

impl View {
    fn paint(&self, dc: HDC) {
        let image = &self.dib;
        if unsafe { BitBlt(dc, 0, 0, image.w, image.h, Some(image.dc), 0, 0, SRCCOPY) }.is_err() {
            self.failed.set(true);
        }
    }
}

pub(super) struct Popup {
    pub panel: Panel,
    pub hwnd: HWND,
    pub alpha: Option<u8>,
    view: Box<View>,
}

impl Popup {
    pub fn open(owner: HWND, skin: &Skin, panel: Panel, title: String) -> AppResult<Self> {
        let r = panel.layout.area;
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        let dib = Dib::new(width, height)?;
        skin.render(&panel, &dib)?;
        let mut ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if skin.alpha.is_some() {
            ex |= WS_EX_LAYERED;
        }
        let hwnd = unsafe {
            // Class styles are fixed by the first registration, not per HWND.
            let name = if skin.shadow {
                CLASS
            } else {
                w!("RustIconLayer.Menu.Flat")
            };
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(None).map_err(error)?.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(error)?,
                lpszClassName: name,
                style: if skin.shadow {
                    CS_DROPSHADOW
                } else {
                    WNDCLASS_STYLES::default()
                },
                lpfnWndProc: Some(proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(error(windows::core::Error::from_thread()));
            }
            let create = |flags| {
                CreateWindowExW(
                    flags,
                    name,
                    w!("右键菜单"),
                    WS_POPUP,
                    r.left,
                    r.top,
                    width,
                    height,
                    Some(owner),
                    None,
                    Some(class.hInstance),
                    None,
                )
            };
            match create(ex) {
                Err(_) if ex.contains(WS_EX_LAYERED) => {
                    ex &= !WS_EX_LAYERED;
                    create(ex).map_err(error)?
                }
                result => result.map_err(error)?,
            }
        };
        let mut tree = access::Tree::new(hwnd, &panel, title);
        tree.update(&panel, false);
        let view = Box::new(View {
            dib,
            tree: Rc::new(RefCell::new(tree)),
            cancelled: Cell::new(false),
            failed: Cell::new(false),
        });
        let mut popup = Self {
            hwnd,
            panel,
            view,
            alpha: skin.alpha.filter(|_| ex.contains(WS_EX_LAYERED)),
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*popup.view as *const View) as isize);
            if let Some(alpha) = popup.alpha
                && SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA).is_err()
            {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED).0 as isize);
                if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 != 0 {
                    return Err("无法切换到不透明菜单窗口".into());
                }
                popup.alpha = None;
            }
            if skin.radius > 0 {
                let d = 2 * skin.radius;
                let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, d, d);
                if !region.is_invalid() && SetWindowRgn(hwnd, Some(region), false) == 0 {
                    let _ = DeleteObject(region.into());
                }
            }
            SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                r.left,
                r.top,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .map_err(error)?;
            let _ = UpdateWindow(hwnd);
        }
        access::notify(hwnd, EVENT_SYSTEM_MENUPOPUPSTART, None);
        access::notify(hwnd, EVENT_OBJECT_FOCUS, popup.panel.layout.selected);
        if crate::session::isolated() {
            crate::check::accessibility::popup(hwnd)?;
        }
        Ok(popup)
    }

    pub fn valid(&self) -> AppResult<bool> {
        if self.view.failed.get() {
            return Err("菜单窗口绘制失败".into());
        }
        Ok(!self.view.cancelled.get() && unsafe { IsWindowVisible(self.hwnd) }.as_bool())
    }

    pub fn redraw(&self, skin: &Skin, expanded: bool) -> AppResult<()> {
        let panel = &self.panel;
        self.view.tree.borrow_mut().update(panel, expanded);
        skin.render(panel, &self.view.dib)?;
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = UpdateWindow(self.hwnd);
        }
        let event = if expanded {
            EVENT_OBJECT_STATECHANGE
        } else {
            EVENT_OBJECT_FOCUS
        };
        access::notify(self.hwnd, event, panel.layout.selected);
        Ok(())
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let key = (&*self.view as *const View) as isize;
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == key {
                access::notify(self.hwnd, EVENT_SYSTEM_MENUPOPUPEND, None);
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const View;
        if let Some(view) = ptr.as_ref() {
            match msg {
                WM_NCDESTROY => {
                    view.cancelled.set(true);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                WM_CANCELMODE
                | WM_CLOSE
                | WM_DPICHANGED
                | WM_DISPLAYCHANGE
                | WM_SETTINGCHANGE
                | WM_DWMCOMPOSITIONCHANGED => {
                    view.cancelled.set(true);
                    return LRESULT(0);
                }
                WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
                WM_GETOBJECT if l.0 as i32 == OBJID_CLIENT.0 => {
                    return access::object(&view.tree, w);
                }
                WM_ERASEBKGND => return LRESULT(1),
                WM_PRINT | WM_PRINTCLIENT => {
                    view.paint(HDC(w.0 as _));
                    return LRESULT(0);
                }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    view.paint(BeginPaint(hwnd, &mut ps));
                    let _ = EndPaint(hwnd, &ps);
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
