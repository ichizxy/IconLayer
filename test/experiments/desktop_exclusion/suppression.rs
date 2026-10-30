//! Same-process proof of selective paint/input interception, NOT a tested
//! Explorer injection or a port of Windhawk's GDI hooks.
use super::{Result, host};
use std::cell::Cell;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{
        Controls::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub const FENCE: RECT = RECT {
    left: 190,
    top: 80,
    right: 400,
    bottom: 280,
};
pub struct State {
    pub index: Cell<i32>,
    pub hide: Cell<bool>,
    pub gate: Cell<bool>,
    pub fence: Cell<bool>,
    pub preview_background: Cell<isize>,
    pub skipped: Cell<u32>,
    pub blocked: Cell<u32>,
    pub notified: Cell<u32>,
}
pub struct Hook {
    pub state: Box<State>,
    window: HWND,
    list: HWND,
}
impl Hook {
    pub fn install(window: HWND, list: HWND, index: i32) -> Result<Self> {
        host::own(window)?;
        host::own(list)?;
        let hook = Self {
            window,
            list,
            state: Box::new(State {
                index: Cell::new(index),
                hide: Cell::new(false),
                gate: Cell::new(false),
                fence: Cell::new(false),
                preview_background: Cell::new(0),
                skipped: Cell::new(0),
                blocked: Cell::new(0),
                notified: Cell::new(0),
            }),
        };
        let data = &*hook.state as *const State as usize;
        unsafe {
            if !SetWindowSubclass(window, Some(notify), 0xdec1, data).as_bool() {
                return Err("Cannot subclass own DefView".into());
            }
            if !SetWindowSubclass(list, Some(input), 0xdec2, data).as_bool() {
                return Err("Cannot subclass own ListView".into());
            }
        }
        Ok(hook)
    }
}
impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.window, Some(notify), 0xdec1);
            let _ = RemoveWindowSubclass(self.list, Some(input), 0xdec2);
        }
    }
}

unsafe extern "system" fn notify(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let state = &*(data as *const State);
        if msg == WM_PRINTCLIENT && state.preview_background.get() != 0 {
            // Transparent ListView asks its parent to paint backgrounds for
            // partial item paints AND the marquee's backing surface. Honor the
            // caller's viewport/clip; a PREPAINT overlay is too late for these.
            let _ = BitBlt(
                HDC(wp.0 as *mut _),
                0,
                0,
                640,
                440,
                Some(HDC(state.preview_background.get() as *mut _)),
                0,
                0,
                SRCCOPY,
            );
            return LRESULT(1);
        }
        if msg == WM_NOTIFY && lp.0 != 0 {
            let header = &*(lp.0 as *const NMHDR);
            if header.code == LVN_ITEMCHANGING && state.gate.get() {
                state.notified.set(state.notified.get() + 1);
                let change = &*(lp.0 as *const NMLISTVIEW);
                if change.iItem == state.index.get()
                    && change.uNewState & (LVIS_SELECTED.0 | LVIS_FOCUSED.0) != 0
                {
                    state.blocked.set(state.blocked.get() + 1);
                    return LRESULT(1);
                }
            }
            if header.code == NM_CUSTOMDRAW {
                let draw = &*(lp.0 as *const NMLVCUSTOMDRAW);
                let original = DefSubclassProc(hwnd, msg, wp, lp);
                if draw.nmcd.dwDrawStage == CDDS_PREPAINT {
                    if state.fence.get() {
                        let brush = CreateSolidBrush(COLORREF(0x00705030));
                        FillRect(draw.nmcd.hdc, &FENCE, brush);
                        let _ = DeleteObject(HGDIOBJ(brush.0));
                    }
                    return LRESULT(original.0 | CDRF_NOTIFYITEMDRAW as isize);
                }
                if draw.nmcd.dwDrawStage == CDDS_ITEMPREPAINT
                    && draw.nmcd.dwItemSpec as i32 == state.index.get()
                    && state.hide.get()
                {
                    state.skipped.set(state.skipped.get() + 1);
                    return LRESULT(CDRF_SKIPDEFAULT as isize);
                }
                return original;
            }
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

unsafe extern "system" fn input(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let state = &*(data as *const State);
        if state.gate.get() && matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN) {
            let mut hit = LVHITTESTINFO {
                pt: POINT {
                    x: lp.0 as i16 as i32,
                    y: (lp.0 >> 16) as i16 as i32,
                },
                ..Default::default()
            };
            SendMessageW(
                hwnd,
                LVM_HITTEST,
                None,
                Some(LPARAM(&mut hit as *mut _ as isize)),
            );
            if hit.iItem == state.index.get() {
                state.blocked.set(state.blocked.get() + 1);
                return LRESULT(0);
            }
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}
